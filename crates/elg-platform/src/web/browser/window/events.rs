//! DOM event listeners and input/drop/composition dispatch for [`super::WebWindow`].

use super::{State, prefers_dark, prefers_reduced_motion};
use crate::translate::key_events;
use crate::web::browser::dom;
use crate::web::browser::drops;
use crate::web::browser::listen::Listener;
use crate::web::browser::shared::request_turn;
use crate::web::translate::{
    altgr_text, button_from_dom, field_keeps_key, keeps_key_from_browser, key_from_dom,
    modifiers_from, text_of_input, text_of_key, wheel_points,
};
use crate::{
    DropEvent, Event, GesturePhase, InputEvent, Key, Modifiers, PointerButton, PointerSource,
    primary_modifier,
};
use elg_core::{Error, seconds_now};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{
    ClipboardEvent, CompositionEvent, DragEvent, EventTarget, FocusEvent, KeyboardEvent,
    MouseEvent, PointerEvent, WheelEvent,
};

impl State {
    /// A drag over the canvas: it begins, and is where it is.
    fn drag_over(&self, event: &DragEvent) {
        drops::allow_drop(event);

        if !self.dragging.replace(true) {
            self.push(InputEvent::Drop(DropEvent::Begin));
        }

        self.push(InputEvent::Drop(DropEvent::Position(self.position(event))));
    }

    /// A key of the page, or of an element of the window's tree: the window's while the keyboard is (the keys of the
    /// text field are taken by its own).
    fn page_key(&self, event: &KeyboardEvent, pressed: bool) {
        let target = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok());
        let in_field = self.field.is(target.clone().map(Into::into));
        let on_the_page = !in_field && target.is_some_and(|target| self.is_ours(&target));

        if on_the_page && !self.page_focused.replace(true) {
            self.refresh_keyboard();
        }

        if on_the_page && self.has_keyboard.get() {
            self.key(event, pressed, false);
        }
    }

    /// Where `event` was, in points from the top left corner of the canvas.
    fn position(&self, event: &MouseEvent) -> (f32, f32) {
        let rect = self.canvas.get_bounding_client_rect();

        (
            (f64::from(event.client_x()) - rect.left()) as f32,
            (f64::from(event.client_y()) - rect.top()) as f32,
        )
    }

    fn pointer_source(event: &PointerEvent) -> PointerSource {
        match event.pointer_type().as_str() {
            "touch" => PointerSource::Touch,
            "pen" => PointerSource::Pen,
            _ => PointerSource::Mouse,
        }
    }

    fn cancel_active_touch(&self) {
        if self.primary_touch.replace(None).is_none() {
            return;
        }

        self.clicks
            .borrow_mut()
            .cancel(self.id, PointerButton::Left);
        self.push(InputEvent::PointerCancel {
            position: self.last_touch_pos.get(),
            button: PointerButton::Left,
            source: PointerSource::Touch,
        });
    }

    fn pointer_moved(&self, event: &PointerEvent) {
        let source = Self::pointer_source(event);

        // Secondary fingers do not move the primary pointer.
        if source == PointerSource::Touch && self.primary_touch.get() != Some(event.pointer_id()) {
            return;
        }

        let position = self.position(event);

        if source == PointerSource::Touch {
            self.last_touch_pos.set(position);
        }

        self.push(InputEvent::PointerMoved {
            position,
            modifiers: modifiers_of_mouse(event),
            source,
        });
    }

    fn pointer_button(&self, event: &PointerEvent, pressed: bool) {
        let position = self.position(event);
        let source = Self::pointer_source(event);
        let button = if source == PointerSource::Touch {
            PointerButton::Left
        } else {
            button_from_dom(event.button())
        };

        if source == PointerSource::Touch {
            let id = event.pointer_id();

            if pressed {
                if self.primary_touch.get().is_some() {
                    if event.is_primary() {
                        // Previous primary touch lost its up/cancel; reset cleanly before starting a new one.
                        self.cancel_active_touch();
                    } else {
                        return;
                    }
                }

                self.primary_touch.set(Some(id));
                self.last_touch_pos.set(position);
            } else if self.primary_touch.get() != Some(id) {
                return;
            } else {
                self.primary_touch.set(None);
                self.last_touch_pos.set(position);
            }
        } else if pressed {
            self.active_button.set(Some(button));
        } else if self.active_button.get() == Some(button) {
            self.active_button.set(None);
        }

        if pressed {
            // The keyboard goes where the user pressed, and the pointer is the canvas's until the
            // release, wherever it goes.
            self.take_keyboard();
            let _ = self.canvas.set_pointer_capture(event.pointer_id());
        }

        let clicks = if pressed {
            self.clicks
                .borrow_mut()
                .press(self.id, button, source, position, seconds_now())
        } else {
            self.clicks.borrow_mut().release(self.id, button)
        };

        self.push(InputEvent::PointerButton {
            pressed,
            position,
            button,
            clicks,
            modifiers: modifiers_of_mouse(event),
            source,
        });
    }

    fn pointer_cancel(&self, event: &PointerEvent) {
        let source = Self::pointer_source(event);
        let button = if source == PointerSource::Touch {
            if self.primary_touch.get() != Some(event.pointer_id()) {
                return;
            }

            self.primary_touch.set(None);
            PointerButton::Left
        } else if event.button() >= 0 {
            let button = button_from_dom(event.button());

            if self.active_button.get() == Some(button) {
                self.active_button.set(None);
            }

            button
        } else {
            self.active_button.take().unwrap_or(PointerButton::Left)
        };

        self.clicks.borrow_mut().cancel(self.id, button);
        self.push(InputEvent::PointerCancel {
            position: self.position(event),
            button,
            source,
        });
    }

    fn wheel(&self, event: &WheelEvent) {
        // The browser's own, where Control is held: zooming the page by a pinch.
        if event.ctrl_key() {
            return;
        }

        event.prevent_default();

        let (dx, dy, precise) = wheel_points(event.delta_x(), event.delta_y(), event.delta_mode());

        self.push(InputEvent::Scroll {
            position: self.position(event),
            dx,
            dy,
            precise,
            phase: GesturePhase::None,
            momentum: false,
            time: seconds_now(),
            modifiers: modifiers_of_mouse(event),
        });
    }

    /// A key, of the canvas or of the text field (`in_field`), whose text comes with its own events instead.
    fn key(&self, event: &KeyboardEvent, pressed: bool, in_field: bool) {
        // The keys of an input method that composes are its own.
        if in_field && (event.is_composing() || event.key() == "Process") {
            return;
        }

        let modifiers = modifiers_from(
            event.shift_key(),
            event.ctrl_key(),
            event.alt_key(),
            event.meta_key(),
        );
        let key = key_from_dom(&event.code(), &event.key());
        let kept = if in_field {
            field_keeps_key(key)
        } else {
            keeps_key_from_browser(key, modifiers)
        };

        if kept {
            event.prevent_default();
        }

        if in_field && key == Key::Letter('V') {
            if pressed && modifiers == primary_modifier() {
                self.field.paste_by_keys.set(Some(elg_core::seconds_now()));
            } else if !pressed {
                self.field.paste_by_keys.set(None);
            }
        }

        let key_text = event.key();
        let text = if in_field {
            None
        } else {
            text_of_key(&key_text)
        };
        let events = key_events(
            pressed,
            key,
            event.repeat(),
            text,
            self.text_input.get(),
            modifiers,
        );

        for event in events {
            self.push(event);
        }

        // AltGr can come as Control and Alt, which make no text; what it types is told here.
        let altgr = event.get_modifier_state("AltGraph");

        if pressed
            && !in_field
            && self.text_input.get()
            && let Some(text) = altgr_text(altgr, modifiers, text)
        {
            self.push(InputEvent::TextCommit(text.to_owned()));
        }
    }

    pub(super) fn listen(
        self: &Rc<Self>,
        document: &web_sys::Document,
    ) -> Result<Vec<Listener>, Error> {
        let canvas: &EventTarget = self.canvas.as_ref();
        let page: &EventTarget = document.as_ref();
        let mut listeners = Vec::new();

        macro_rules! on {
            ($target:expr, $name:literal, $passive:expr, |$s:ident, $e:ident: $ty:ty| $body:expr) => {{
                let $s = self.clone();

                listeners.push(Listener::new($target, $name, $passive, move |$e: $ty| {
                    $body
                })?);
            }};
        }

        on!(canvas, "pointermove", true, |s, e: PointerEvent| s
            .pointer_moved(&e));
        on!(canvas, "dragenter", false, |s, e: DragEvent| s
            .drag_over(&e));
        on!(canvas, "dragover", false, |s, e: DragEvent| s.drag_over(&e));
        on!(canvas, "dragleave", true, |s, _e: DragEvent| {
            if s.dragging.replace(false) {
                s.push(InputEvent::Drop(DropEvent::Cancelled));
            }
        });
        on!(canvas, "drop", false, |s, e: DragEvent| {
            s.dragging.set(false);
            drops::dropped(&e, s.position(&e), s.shared.clone(), s.id);
        });
        on!(canvas, "pointerdown", true, |s, e: PointerEvent| s
            .pointer_button(&e, true));
        on!(canvas, "pointerup", true, |s, e: PointerEvent| s
            .pointer_button(&e, false));
        on!(canvas, "pointercancel", true, |s, e: PointerEvent| s
            .pointer_cancel(&e));
        on!(canvas, "pointerleave", true, |s, e: PointerEvent| {
            if Self::pointer_source(&e) != PointerSource::Touch && e.buttons() == 0 {
                s.push(InputEvent::PointerLeft);
            }
        });
        on!(canvas, "wheel", false, |s, e: WheelEvent| s.wheel(&e));
        // The menu of the browser is not what a right press is for.
        on!(canvas, "contextmenu", false, |_s, e: web_sys::Event| e
            .prevent_default());
        // A press leaves the keyboard where `take_keyboard` put it, and does not select the page's text.
        on!(canvas, "mousedown", false, |_s, e: MouseEvent| e
            .prevent_default());
        on!(page, "keydown", false, |s, e: KeyboardEvent| s
            .page_key(&e, true));
        on!(page, "keyup", false, |s, e: KeyboardEvent| s
            .page_key(&e, false));
        on!(page, "focusin", true, |s, _e: FocusEvent| s
            .refresh_keyboard());
        on!(page, "focusout", true, |s, _e: FocusEvent| s
            .refresh_keyboard());

        let browser = dom::window()?;
        let browser: &EventTarget = browser.as_ref();

        on!(browser, "focus", true, |s, _e: FocusEvent| {
            s.page_focused.set(true);
            s.refresh_keyboard();
        });
        on!(browser, "blur", true, |s, _e: FocusEvent| {
            s.page_focused.set(false);
            s.cancel_active_touch();
            s.refresh_keyboard();
        });

        let field: &EventTarget = self.field.target();

        on!(field, "keydown", false, |s, e: KeyboardEvent| s
            .key(&e, true, true));
        on!(field, "keyup", false, |s, e: KeyboardEvent| s
            .key(&e, false, true));
        on!(
            field,
            "compositionstart",
            true,
            |s, _e: CompositionEvent| s.field.composing.set(true)
        );
        on!(
            field,
            "compositionupdate",
            true,
            |s, e: CompositionEvent| {
                let text = e.data().unwrap_or_default();
                let cursor = s.field.composition_cursor(&text);

                s.push(InputEvent::TextComposition { text, cursor });
            }
        );
        on!(field, "compositionend", true, |s, e: CompositionEvent| {
            s.field.composing.set(false);
            s.push(InputEvent::TextComposition {
                text: String::new(),
                cursor: 0,
            });

            if let Some(text) = e.data().filter(|text| !text.is_empty()) {
                s.push(InputEvent::TextCommit(text));
            }

            s.field.clear();
        });
        on!(field, "input", true, |s, e: web_sys::InputEvent| {
            if e.is_composing() || s.field.composing.get() {
                return;
            }

            if let Some(text) = text_of_input(&e.input_type(), e.data()) {
                s.push(InputEvent::TextCommit(text));
            }

            s.field.clear();
        });
        // The text (and optional HTML) of a paste is the clipboard's; the app pastes it with its keys, and a paste
        // from the browser's menu, which has none, is typed.
        on!(field, "paste", false, |s, e: ClipboardEvent| {
            e.prevent_default();

            let data = e.clipboard_data();
            let text = data
                .as_ref()
                .and_then(|data| data.get_data("text/plain").ok())
                .unwrap_or_default();
            let html = data
                .as_ref()
                .and_then(|data| data.get_data("text/html").ok())
                .filter(|value| !value.is_empty());

            s.shared.clipboard().received(text.clone(), html);

            let by_keys = s
                .field
                .paste_by_keys
                .replace(None)
                .is_some_and(|at| elg_core::seconds_now() - at < 0.25);

            if !by_keys && !text.is_empty() {
                s.push(InputEvent::TextCommit(text));
            }
        });
        // Zooming the page changes the scale of the display and no element is resized by it.
        let window = dom::window()?;
        let window: &EventTarget = window.as_ref();

        on!(window, "resize", true, |s, _e: web_sys::Event| {
            s.refresh_environment_metrics();
            request_turn();
        });
        on!(window, "hashchange", true, |s, _e: web_sys::Event| {
            if let Ok(win) = dom::window()
                && let Ok(href) = win.location().href()
                && !href.is_empty()
            {
                s.shared.push(Event::OpenUrls(vec![href]));
            }
        });
        on!(page, "visibilitychange", true, |s, _e: web_sys::Event| {
            let visible = !dom::tab_hidden();

            s.tab_visible.set(visible);
            if !visible {
                s.cancel_active_touch();
            }
            s.shared.push(Event::VisibilityChanged {
                window: s.id,
                visible,
            });
        });
        on!(page, "fullscreenchange", true, |s, _e: web_sys::Event| {
            let fullscreen =
                dom::document().is_ok_and(|document| document.fullscreen_element().is_some());

            s.shared.push(Event::FullscreenChanged {
                window: s.id,
                fullscreen,
            });
        });

        // The scheme of the system changes while the page is open.
        if let Some(query) = prefers_dark() {
            let target: &EventTarget = query.as_ref();

            on!(target, "change", true, |s, _e: web_sys::Event| {
                s.shared.push(Event::DarkModeChanged {
                    window: s.id,
                    dark: prefers_dark().is_some_and(|query| query.matches()),
                });
            });
        }

        // The user's reduced-motion preference changes while the page is open.
        if let Some(query) = prefers_reduced_motion() {
            let target: &EventTarget = query.as_ref();

            on!(target, "change", true, |s, _e: web_sys::Event| {
                s.shared.push(Event::ReducedMotionChanged {
                    window: s.id,
                    reduced: prefers_reduced_motion().is_some_and(|query| query.matches()),
                });
            });
        }

        Ok(listeners)
    }
}

fn modifiers_of_mouse(event: &MouseEvent) -> Modifiers {
    modifiers_from(
        event.shift_key(),
        event.ctrl_key(),
        event.alt_key(),
        event.meta_key(),
    )
}

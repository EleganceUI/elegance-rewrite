//! A window of a page: a canvas that fills what is given it, and what the user does over it.

mod events;

use super::accessibility::{self, PageAccess};
use super::dom::{self, js_error};
use super::listen::Listener;
use super::shared::Shared;
use super::text_field::TextField;
use crate::translate::Clicks;
use crate::{Cursor, Event, Handles, InputEvent, Window, WindowDesc, WindowId};
use elg_core::{Error, ErrorKind};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle, WebDisplayHandle, WebWindowHandle};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::HtmlCanvasElement;

/// The look of a canvas that is a window: as large as the element it is in, kept from scrolling the
/// page by touch, and with no outline when it has the keyboard.
const CANVAS_STYLE: &str = "display:block;width:100%;height:100%;touch-action:none;outline:none;";

/// Hidden element used to probe CSS `env(safe-area-inset-*)` values via `getComputedStyle`.
const SAFE_AREA_PROBE_STYLE: &str = "position:fixed;top:0;left:0;width:0;height:0;visibility:hidden;pointer-events:none;padding-top:env(safe-area-inset-top,0px);padding-right:env(safe-area-inset-right,0px);padding-bottom:env(safe-area-inset-bottom,0px);padding-left:env(safe-area-inset-left,0px);";

/// What the listeners and the window both know, which is all of what a window is.
pub(super) struct State {
    pub(super) id: WindowId,
    pub(super) canvas: HtmlCanvasElement,
    pub(super) shared: Rc<Shared>,
    /// The size of what is drawn on, in device pixels; the canvas has this size as its own.
    pub(super) pixel_size: Cell<(u32, u32)>,
    pub(super) scale: Cell<f32>,
    /// Whether the tab is shown to the user.
    pub(super) tab_visible: Cell<bool>,
    /// Whether the app has the window shown (it is hidden with `display: none`).
    pub(super) shown: Cell<bool>,
    /// Whether keys make text, which is when something that takes text has the focus.
    pub(super) text_input: Cell<bool>,
    /// What has the keyboard while text is typed.
    pub(super) field: TextField,
    /// Something is dragged over the canvas from outside the page.
    pub(super) dragging: Cell<bool>,
    pub(super) clicks: RefCell<Clicks>,
    /// The DOM `pointer_id` of the primary active touch contact, if any.
    pub(super) primary_touch: Cell<Option<i32>>,
    /// Last known canvas position of the active primary touch contact, used on synthetic cancel.
    pub(super) last_touch_pos: Cell<(f32, f32)>,
    /// Most recently pressed non-touch pointer button, used if `pointercancel` reports `-1`.
    pub(super) active_button: Cell<Option<crate::PointerButton>>,
    /// The window has the keyboard (`keyboard_is_ours`), as it was last told.
    pub(super) has_keyboard: Cell<bool>,
    /// The page has the keyboard of the system: from the browser's window having it, or a press or a key in the page,
    /// until the browser's window loses it. Not `Document::has_focus`, which is false in a tab of a browser that runs
    /// without a window, where presses and keys still come.
    pub(super) page_focused: Cell<bool>,
    /// Hidden probe element for `env(safe-area-inset-*)` computed styles, if attached.
    pub(super) safe_area_probe: Option<web_sys::HtmlElement>,
    /// Most recently reported physical safe-area insets.
    pub(super) safe_area: Cell<elg_geometry::SafeAreaInsets>,
    /// Most recently reported root text scale factor.
    pub(super) text_scale: Cell<f32>,
}

pub(in crate::web::browser) struct WebWindow {
    state: Rc<State>,
    access: PageAccess,
    _listeners: Vec<Listener>,
    _observer: Observer,
}

/// Tells when the canvas changes size, until it is dropped.
struct Observer {
    observer: web_sys::ResizeObserver,
    _closure: Closure<dyn FnMut(js_sys::Array, web_sys::ResizeObserver)>,
}

impl Drop for Observer {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

impl WebWindow {
    /// Makes the canvas, puts it in `mount`, and starts to listen. The canvas is in the document
    /// when this returns, which the graphics library needs to find it by its handle.
    pub(in crate::web::browser) fn create(
        id: WindowId,
        desc: &WindowDesc,
        canvas: HtmlCanvasElement,
        shared: Rc<Shared>,
    ) -> Result<Self, Error> {
        let document = dom::document()?;

        document.set_title(&desc.title);
        hide_canvas(&canvas);

        let field = TextField::make(&canvas)?;
        let access = PageAccess::make(id, &canvas, field.element(), shared.clone());
        let state = Rc::new(State::new(id, canvas, field, shared, desc.size));
        let listeners = state.listen(&document)?;
        let observer = state.observe()?;

        state.refresh_keyboard();

        Ok(Self {
            state,
            access,
            _listeners: listeners,
            _observer: observer,
        })
    }

    /// Gives the screen readers of the page the tree of the window.
    pub(in crate::web::browser) fn update_accessibility(&self, tree: &crate::AccessSnapshot) {
        self.access.update(tree);
    }

    /// Looks for a change of the size of the canvas or the scale of the display, which tells of it
    /// when there is one. The browser says of the first itself; the second it does not say.
    pub(in crate::web::browser) fn refresh(&self) {
        self.state.refresh();
    }
}

/// Makes the canvas of the window `id` and puts it in `mount`. It is in the document when this
/// returns, which the graphics library needs to find it by its handle, and which is before the
/// window is made: the graphics are chosen for a canvas, so it must be there first.
pub(in crate::web::browser) fn make_canvas(
    id: WindowId,
    mount: &web_sys::Element,
) -> Result<HtmlCanvasElement, Error> {
    let canvas: HtmlCanvasElement = dom::document()?
        .create_element("canvas")
        .map_err(|error| js_error("the canvas was not made", error))?
        .dyn_into()
        .map_err(|_| Error::new(ErrorKind::Platform, "a canvas is not a canvas"))?;

    // The handle that wgpu finds the canvas by. The canvas never has the keyboard (see `keyboard_is_ours`).
    canvas
        .set_attribute("data-raw-handle", &id.0.to_string())
        .map_err(|error| js_error("the canvas was refused an attribute", error))?;

    canvas.style().set_css_text(CANVAS_STYLE);
    mount
        .append_child(&canvas)
        .map_err(|error| js_error("the canvas was not put in the page", error))?;

    Ok(canvas)
}

/// Takes the canvas out of what screen readers are told: what is in it is told by the elements of the window's tree
/// (`accessibility`), laid over it. As a picture, or an application, it was one more thing that covered the whole
/// page, which VoiceOver stopped on and asked to be gone into, where its content was not. A browser tells of the
/// element that has the keyboard whatever hides it, which is why the canvas never has it.
fn hide_canvas(canvas: &HtmlCanvasElement) {
    let _ = canvas.set_attribute("aria-hidden", "true");
}

/// The handles that name the canvas of the window `id`, which `make_canvas` made.
pub(in crate::web::browser) fn canvas_handles(id: WindowId) -> Handles {
    Handles {
        display: RawDisplayHandle::Web(WebDisplayHandle::new()),
        window: RawWindowHandle::Web(WebWindowHandle::new(id.0)),
        surface: None,
        step: None,
        swapchain: None,
    }
}

impl Drop for WebWindow {
    fn drop(&mut self) {
        self.state.clicks.borrow_mut().forget(self.state.id);
        if let Some(probe) = &self.state.safe_area_probe {
            probe.remove();
        }
        self.state.canvas.remove();
    }
}

impl State {
    fn new(
        id: WindowId,
        canvas: HtmlCanvasElement,
        field: TextField,
        shared: Rc<Shared>,
        wanted: (f32, f32),
    ) -> Self {
        let scale = dom::device_pixel_ratio();
        let rect = canvas.get_bounding_client_rect();

        // A canvas that is not laid out yet, or has no room, is the size that was asked for.
        let (width, height) = if rect.width() >= 1.0 && rect.height() >= 1.0 {
            (rect.width() as f32, rect.height() as f32)
        } else {
            wanted
        };

        let pixels = pixels_of((width, height), scale);

        canvas.set_width(pixels.0);
        canvas.set_height(pixels.1);

        let safe_area_probe = make_safe_area_probe();
        let initial_safe_area = safe_area_probe
            .as_ref()
            .map(read_safe_area_probe)
            .unwrap_or(elg_geometry::SafeAreaInsets::ZERO);
        let initial_text_scale = read_root_text_scale();

        Self {
            id,
            canvas,
            shared,
            pixel_size: Cell::new(pixels),
            scale: Cell::new(scale),
            tab_visible: Cell::new(!dom::tab_hidden()),
            shown: Cell::new(true),
            text_input: Cell::new(false),
            field,
            dragging: Cell::new(false),
            clicks: RefCell::new(Clicks::default()),
            primary_touch: Cell::new(None),
            last_touch_pos: Cell::new((0.0, 0.0)),
            active_button: Cell::new(None),
            has_keyboard: Cell::new(false),
            page_focused: Cell::new(
                dom::document().is_ok_and(|document| document.has_focus().unwrap_or(false)),
            ),
            safe_area_probe,
            safe_area: Cell::new(initial_safe_area),
            text_scale: Cell::new(initial_text_scale),
        }
    }

    pub(super) fn push(&self, event: InputEvent) {
        self.shared.push(Event::Input {
            window: self.id,
            event,
        });
    }

    fn focus_changed(&self, focused: bool) {
        self.shared.push(Event::FocusChanged {
            window: self.id,
            focused,
        });
    }

    /// Whether the window has the keyboard: the page has it, and in the page nothing has it (its body has it) but the
    /// window's text field. The keys of the window are the page's, then, and an element of a page that the app is
    /// part of keeps the keys it has.
    fn keyboard_is_ours(&self) -> bool {
        let Ok(document) = dom::document() else {
            return false;
        };

        if !self.page_focused.get() {
            return false;
        }

        match document.active_element() {
            Some(active) => self.is_ours(&active),
            None => true,
        }
    }

    /// Whether `element` is the page itself: what has the keyboard where no element has it.
    fn is_the_page(&self, element: &web_sys::Element) -> bool {
        let Ok(document) = dom::document() else {
            return false;
        };
        let element: &wasm_bindgen::JsValue = element.as_ref();
        let is = |other: Option<&wasm_bindgen::JsValue>| other == Some(element);

        is(document.body().as_ref().map(AsRef::as_ref))
            || is(document.document_element().as_ref().map(AsRef::as_ref))
    }

    /// Whether `element` having the keyboard is the window having it: the page itself, the window's text field, or an
    /// element of its tree for screen readers.
    pub(super) fn is_ours(&self, element: &web_sys::Element) -> bool {
        let tree = format!("[{}=\"{}\"]", accessibility::ROOT, self.id.0);

        self.is_the_page(element)
            || self.field.is(Some(element.clone().into()))
            || element.closest(&tree).ok().flatten().is_some()
    }

    /// Tells the app whether the window has the keyboard, where that changed.
    pub(super) fn refresh_keyboard(&self) {
        let ours = self.keyboard_is_ours();

        if self.has_keyboard.replace(ours) != ours {
            self.focus_changed(ours);
        }
    }

    /// Gives the window the keyboard, as a press on it does: an element of the page that has it lets go of it.
    pub(super) fn take_keyboard(&self) {
        let active = dom::document()
            .ok()
            .and_then(|document| document.active_element());

        self.page_focused.set(true);

        if let Some(active) = active
            && !self.is_ours(&active)
            && let Ok(active) = active.dyn_into::<web_sys::HtmlElement>()
        {
            let _ = active.blur();
        }

        self.refresh_keyboard();
    }

    /// Brings the size, scale, safe-area insets, and text scale in line with the page, and tells
    /// of what changed.
    pub(super) fn refresh(&self) {
        self.refresh_environment_metrics();

        let rect = self.canvas.get_bounding_client_rect();

        // A canvas that is hidden or has no room keeps the size it had.
        if rect.width() < 1.0 || rect.height() < 1.0 {
            return;
        }

        let scale = dom::device_pixel_ratio();
        let pixels = pixels_of((rect.width() as f32, rect.height() as f32), scale);
        let scale_changed = scale != self.scale.get();
        let size_changed = pixels != self.pixel_size.get();

        if !scale_changed && !size_changed {
            return;
        }

        self.scale.set(scale);
        self.pixel_size.set(pixels);
        self.canvas.set_width(pixels.0);
        self.canvas.set_height(pixels.1);

        if scale_changed {
            self.shared.push(Event::ScaleChanged {
                window: self.id,
                scale,
            });
        }

        if size_changed {
            self.shared.push(Event::Resized {
                window: self.id,
                pixel_size: pixels,
            });
        }
    }

    pub(super) fn refresh_environment_metrics(&self) {
        if let Some(probe) = &self.safe_area_probe {
            let insets = read_safe_area_probe(probe);
            if self.safe_area.replace(insets) != insets {
                self.shared.push(Event::SafeAreaInsetsChanged {
                    window: self.id,
                    insets,
                });
            }
        }

        let text_scale = read_root_text_scale();
        if self.text_scale.replace(text_scale).to_bits() != text_scale.to_bits() {
            self.shared.push(Event::TextScaleChanged {
                window: self.id,
                scale: text_scale,
            });
        }
    }

    fn observe(self: &Rc<Self>) -> Result<Observer, Error> {
        let state = self.clone();
        let closure = Closure::<dyn FnMut(js_sys::Array, web_sys::ResizeObserver)>::new(
            move |_entries, _observer| state.refresh(),
        );
        let observer = web_sys::ResizeObserver::new(closure.as_ref().unchecked_ref())
            .map_err(|error| js_error("the size of the canvas cannot be watched", error))?;

        observer.observe(&self.canvas);

        Ok(Observer {
            observer,
            _closure: closure,
        })
    }
}

/// The size in device pixels of something `size` points large: at least one pixel each way.
fn pixels_of(size: (f32, f32), scale: f32) -> (u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let pixels = |points: f32| {
        if points.is_finite() {
            (points * scale).round().clamp(1.0, 16384.0) as u32
        } else {
            1
        }
    };

    (pixels(size.0), pixels(size.1))
}

/// The media query that says whether the person has set the dark scheme.
pub(super) fn prefers_dark() -> Option<web_sys::MediaQueryList> {
    web_sys::window()?
        .match_media("(prefers-color-scheme: dark)")
        .ok()
        .flatten()
}

/// The media query that says whether the person prefers reduced motion.
pub(super) fn prefers_reduced_motion() -> Option<web_sys::MediaQueryList> {
    web_sys::window()?
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
}

fn make_safe_area_probe() -> Option<web_sys::HtmlElement> {
    let document = dom::document().ok()?;
    let probe: web_sys::HtmlElement = document.create_element("div").ok()?.dyn_into().ok()?;
    probe.style().set_css_text(SAFE_AREA_PROBE_STYLE);
    let _ = probe.set_attribute("aria-hidden", "true");
    let host: web_sys::Node = document
        .body()
        .map(Into::into)
        .or_else(|| document.document_element().map(Into::into))?;
    host.append_child(&probe).ok()?;

    Some(probe)
}

fn read_safe_area_probe(probe: &web_sys::HtmlElement) -> elg_geometry::SafeAreaInsets {
    let Some(window) = web_sys::window() else {
        return elg_geometry::SafeAreaInsets::ZERO;
    };
    let Ok(Some(style)) = window.get_computed_style(probe) else {
        return elg_geometry::SafeAreaInsets::ZERO;
    };
    let px = |prop: &str| {
        style
            .get_property_value(prop)
            .ok()
            .map_or(0.0, |raw| crate::probe::a11y::parse_css_px(&raw))
    };

    elg_geometry::SafeAreaInsets::new(
        px("padding-top"),
        px("padding-left"),
        px("padding-bottom"),
        px("padding-right"),
    )
    .sanitized()
}

fn read_root_text_scale() -> f32 {
    let Some(window) = web_sys::window() else {
        return 1.0;
    };
    let Some(root) = window
        .document()
        .and_then(|document| document.document_element())
    else {
        return 1.0;
    };
    let Ok(Some(style)) = window.get_computed_style(&root) else {
        return 1.0;
    };
    let Ok(raw) = style.get_property_value("font-size") else {
        return 1.0;
    };

    crate::probe::a11y::text_scale_from_root_font_size(crate::probe::a11y::parse_css_px(&raw))
}

fn css_cursor(cursor: Cursor) -> &'static str {
    match cursor {
        Cursor::Default => "default",
        Cursor::Pointer => "pointer",
        Cursor::Text => "text",
        Cursor::Crosshair => "crosshair",
        Cursor::Move => "move",
        Cursor::Wait => "wait",
        Cursor::Progress => "progress",
        Cursor::ResizeHorizontal => "ew-resize",
        Cursor::ResizeVertical => "ns-resize",
        Cursor::ResizeNwse => "nwse-resize",
        Cursor::ResizeNesw => "nesw-resize",
        Cursor::NotAllowed => "not-allowed",
    }
}

impl Window for WebWindow {
    fn id(&self) -> WindowId {
        self.state.id
    }

    fn pixel_size(&self) -> (u32, u32) {
        self.state.pixel_size.get()
    }

    fn scale(&self) -> f32 {
        self.state.scale.get()
    }

    fn visible(&self) -> bool {
        self.state.shown.get() && self.state.tab_visible.get()
    }

    fn dark_mode(&self) -> Option<bool> {
        prefers_dark().map(|query| query.matches())
    }

    fn reduced_motion(&self) -> bool {
        prefers_reduced_motion().is_some_and(|query| query.matches())
    }

    fn text_scale(&self) -> f32 {
        self.state.text_scale.get()
    }

    fn safe_area_insets(&self) -> elg_geometry::SafeAreaInsets {
        self.state.safe_area.get()
    }

    fn current_monitor(&self) -> Option<crate::MonitorInfo> {
        dom::current_monitor()
    }

    // The title of the page is the title of its window: a page has one.
    fn set_title(&self, title: &str) {
        if let Ok(document) = dom::document() {
            document.set_title(title);
        }
    }

    fn show(&self) {
        self.state.shown.set(true);

        let _ = self.state.canvas.style().remove_property("display");
        let _ = self.state.canvas.style().set_property("display", "block");
    }

    fn hide(&self) {
        self.state.shown.set(false);

        let _ = self.state.canvas.style().set_property("display", "none");
    }

    // The page lays the canvas out, so the size is not the app's to ask for.
    fn request_size(&self, _size: (f32, f32)) {}

    fn request_fullscreen(&self, fullscreen: bool) {
        if fullscreen {
            let _ = self.state.canvas.request_fullscreen();
        } else if let Ok(document) = dom::document() {
            document.exit_fullscreen();
        }
    }

    fn set_cursor(&self, cursor: Cursor) {
        let _ = self
            .state
            .canvas
            .style()
            .set_property("cursor", css_cursor(cursor));
    }

    fn start_text_input(&self, _secure: bool) {
        let state = &self.state;

        state.text_input.set(true);
        state.field.set_in_use(true);

        // The window keeps the keyboard it has; one that has none is not given it.
        if state.has_keyboard.get() {
            state.field.focus();
        }
    }

    fn stop_text_input(&self) {
        let state = &self.state;

        state.text_input.set(false);
        state.field.set_in_use(false);

        if state.field.has_focus() {
            state.field.blur();
        }
    }

    fn set_text_input_area(&self, area: (f32, f32, f32, f32), cursor: f32) {
        let rect = self.state.canvas.get_bounding_client_rect();

        self.state
            .field
            .place((rect.left(), rect.top()), area, cursor);
    }

    fn focus(&self) {
        self.state.take_keyboard();
    }

    fn request_close(&self) {
        self.state.shared.push(Event::CloseRequested(self.state.id));
    }

    fn handles(&self) -> Result<Handles, Error> {
        Ok(canvas_handles(self.state.id))
    }
}

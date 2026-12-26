//! The handlers that views are given with modifiers, and the modifiers.

use crate::controls::control::IntoBinding;
use crate::environment::EnvironmentValues;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Prop};
use crate::events::callback;
use crate::events::event_element::{
    DisabledKey, EventElement, HoverDelayKey, InControlKey, PointerStyleGivenKey, handled,
    handled_marking, handler_ref,
};
use crate::events::focus::{FocusKey, FocusScopeHandler};
use crate::events::focus_ring::Ring;
use crate::events::gestures::{
    DragEvent, DragGesture, Gesture, LongPressGesture, MagnifyGesture, RotateGesture,
    TwoFingerDoubleTapGesture,
};
use crate::events::target::EventBinding;
use crate::events::{
    ClickEvent, ClickOptions, EventHandler, EventPhase, EventResult, FocusRole, GestureOptions,
    HoverDelay, KeyEvent, KeyKind, MagnifyEvent, PointerEvent, PointerKind, PointerStyle,
    RotateEvent, ScrollEvent, TextInputEvent, contains,
};
use crate::tree::{Change, ElementId};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{Point, Rect};
use elg_platform::{Key, Modifiers, PointerButton};
use elg_reactive::{Binding, State, effect, untrack};
use std::cell::Cell;
use std::rc::Rc;

fn mark_in_control(environment: &mut EnvironmentValues) {
    environment.set::<InControlKey>(true);
}

fn mark_pointer_style_given(environment: &mut EnvironmentValues) {
    environment.set::<PointerStyleGivenKey>(true);
}

/// Where `location` is from the top left corner of `frame`.
fn relative(location: Point, frame: Rect) -> Point {
    Point::new(location.x - frame.x, location.y - frame.y)
}

struct ClickHandler {
    action: Rc<dyn Fn(&ClickEvent)>,
    options: ClickOptions,
    pressed: bool,
}

impl EventHandler for ClickHandler {
    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        if event.kind == PointerKind::Cancel {
            self.pressed = false;

            return EventResult::NONE;
        }

        if event.button != self.options.button {
            return EventResult::NONE;
        }

        let count = self.options.count.max(1);

        match event.kind {
            PointerKind::Down => {
                // A handler for more clicks leaves the first ones to the handlers outside it.
                if event.click_count < count {
                    return EventResult::NONE;
                }

                self.pressed = true;

                EventResult {
                    consumed: true,
                    cancellable: true,
                    ..EventResult::NONE
                }
            }
            PointerKind::Up => {
                let counts =
                    event.click_count >= count && (event.click_count - count).is_multiple_of(count);
                let fire = self.pressed && contains(frame, event.location) && counts;

                self.pressed = false;

                if fire {
                    (self.action)(&ClickEvent {
                        location: relative(event.location, frame),
                        window_location: event.window_location,
                        button: event.button,
                        modifiers: event.modifiers,
                        click_count: event.click_count,
                    });
                }

                EventResult::consumed()
            }
            _ => EventResult::NONE,
        }
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.action = other.action.clone();
        self.options = other.options;

        true
    }
}

struct HoverHandler {
    action: Rc<dyn Fn(bool)>,
    delay: Option<HoverDelay>,
}

impl EventHandler for HoverHandler {
    fn hover(&mut self, inside: bool) -> EventResult {
        (self.action)(inside);

        EventResult::NONE
    }

    fn hover_delay(&self) -> Option<HoverDelay> {
        self.delay
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.action = other.action.clone();
        self.delay = other.delay;

        true
    }
}

struct HoverBindingHandler {
    binding: Binding<bool>,
    hovered: bool,
}

impl Drop for HoverBindingHandler {
    fn drop(&mut self) {
        if self.hovered {
            self.binding.set(false);
        }
    }
}

impl EventHandler for HoverBindingHandler {
    fn hover(&mut self, inside: bool) -> EventResult {
        self.hovered = inside;
        self.binding.set(inside);

        EventResult::NONE
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.binding = other.binding;

        if self.hovered && self.binding.is_alive() && !untrack(|| self.binding.get()) {
            self.binding.set(true);
        }

        true
    }
}

struct HoverPositionHandler {
    action: Rc<dyn Fn(Option<Point>)>,
    last_position: Option<Point>,
}

impl EventHandler for HoverPositionHandler {
    fn phase(&self) -> EventPhase {
        EventPhase::Capture
    }

    fn hover_delay(&self) -> Option<HoverDelay> {
        Some(HoverDelay::default())
    }

    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        if event.kind == PointerKind::Hover {
            let local = relative(event.location, frame);

            if self.last_position != Some(local) {
                self.last_position = Some(local);
                (self.action)(Some(local));
            }
        }

        EventResult::NONE
    }

    fn hover(&mut self, inside: bool) -> EventResult {
        if !inside && self.last_position.take().is_some() {
            (self.action)(None);
        }

        EventResult::NONE
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.action = other.action.clone();

        true
    }
}

struct KeyHandler {
    action: Rc<dyn Fn(&KeyEvent) -> bool>,
    phase: EventPhase,
}

impl EventHandler for KeyHandler {
    fn key(&mut self, event: &KeyEvent) -> EventResult {
        EventResult::consumed_if((self.action)(event))
    }

    fn phase(&self) -> EventPhase {
        self.phase
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.action = other.action.clone();
        self.phase = other.phase;

        true
    }
}

struct KeepsFocusHandler;

impl EventHandler for KeepsFocusHandler {
    fn focus_role(&self) -> FocusRole {
        FocusRole::KeepsOnPress
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        other
            .as_any_handler()
            .is_some_and(|other| other.is::<Self>())
    }
}

/// Lets a press on the view or inside it leave focus where it is, though Tab comes to what is in it.
pub(crate) fn keeps_focus_on_press(view: View) -> View {
    handled(view, |_| handler_ref(KeepsFocusHandler))
}

struct CommandHandler {
    action: Rc<dyn Fn(&str) -> bool>,
}

impl EventHandler for CommandHandler {
    fn command(&mut self, command: &str) -> EventResult {
        EventResult::consumed_if((self.action)(command))
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.action = other.action.clone();

        true
    }
}

/// Says what contexts of the keymap know a view by.
struct KeyContextHandler {
    words: Prop<String>,
    environment: EnvironmentValues,
}

impl EventHandler for KeyContextHandler {
    fn key_context(&self) -> Option<String> {
        Some(untrack(|| self.words.get(&self.environment)))
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.words = other.words.clone();
        self.environment = other.environment.clone();

        true
    }
}

struct PlainShortcutsHandler {
    on: Prop<bool>,
    environment: EnvironmentValues,
}

impl EventHandler for PlainShortcutsHandler {
    fn plain_shortcuts(&self) -> Option<bool> {
        Some(untrack(|| self.on.get(&self.environment)))
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.on = other.on.clone();
        self.environment = other.environment.clone();

        true
    }
}

struct PointerHandler {
    action: Rc<dyn Fn(&PointerEvent) -> bool>,
    phase: EventPhase,
}

impl EventHandler for PointerHandler {
    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        let local = PointerEvent {
            location: relative(event.location, frame),
            ..*event
        };

        EventResult::consumed_if((self.action)(&local))
    }

    fn phase(&self) -> EventPhase {
        self.phase
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.action = other.action.clone();
        self.phase = other.phase;

        true
    }
}

struct ScrollHandler {
    action: Rc<dyn Fn(&ScrollEvent) -> bool>,
    phase: EventPhase,
}

impl EventHandler for ScrollHandler {
    fn scroll(&mut self, event: &ScrollEvent, frame: Rect) -> EventResult {
        let local = ScrollEvent {
            location: relative(event.location, frame),
            ..*event
        };

        EventResult::consumed_if((self.action)(&local))
    }

    fn phase(&self) -> EventPhase {
        self.phase
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.action = other.action.clone();
        self.phase = other.phase;

        true
    }
}

struct TextInputHandler {
    action: Rc<dyn Fn(&TextInputEvent) -> bool>,
    phase: EventPhase,
}

impl EventHandler for TextInputHandler {
    /// A capture handler hears what is typed into a view inside it, and is not a stop itself.
    fn focusable(&self) -> bool {
        self.phase == EventPhase::Bubble
    }

    fn accepts_text_input(&self) -> bool {
        self.phase == EventPhase::Bubble
    }

    fn phase(&self) -> EventPhase {
        self.phase
    }

    fn text_input(&mut self, event: &TextInputEvent) -> EventResult {
        EventResult::consumed_if((self.action)(event))
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.action = other.action.clone();
        self.phase = other.phase;

        true
    }
}

struct PointerStyleHandler {
    style: Prop<PointerStyle>,
    environment: crate::environment::EnvironmentValues,
}

impl EventHandler for PointerStyleHandler {
    /// Read when the pointer is asked about, and not by an effect: a style that changes shows at
    /// the next event.
    fn pointer_style(&self, _location: Point) -> PointerStyle {
        untrack(|| self.style.get(&self.environment))
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.style = other.style.clone();
        self.environment = other.environment.clone();

        true
    }
}

struct FocusableHandler {
    focusable: bool,
}

impl EventHandler for FocusableHandler {
    fn focusable(&self) -> bool {
        self.focusable
    }

    fn focus_role(&self) -> FocusRole {
        if self.focusable {
            FocusRole::Plain
        } else {
            FocusRole::Blocks
        }
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.focusable = other.focusable;

        true
    }
}

struct WindowDragHandler {
    enabled: bool,
}

impl EventHandler for WindowDragHandler {
    fn covers_frame(&self) -> bool {
        self.enabled
    }

    fn drags_window(&self) -> bool {
        self.enabled
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.enabled = other.enabled;

        true
    }
}

/// A left click inside, or Space or Enter while it has focus, while enabled.
struct ActivateHandler {
    action: Rc<dyn Fn()>,
    environment: crate::environment::EnvironmentValues,
    pressed: bool,
}

impl ActivateHandler {
    fn enabled(&self) -> bool {
        untrack(|| !self.environment.get::<DisabledKey>())
    }
}

impl EventHandler for ActivateHandler {
    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        if event.kind == PointerKind::Cancel {
            self.pressed = false;

            return EventResult::NONE;
        }

        if event.button != PointerButton::Left {
            return EventResult::NONE;
        }

        match event.kind {
            PointerKind::Down if self.enabled() => {
                self.pressed = true;

                EventResult {
                    consumed: true,
                    cancellable: true,
                    ..EventResult::NONE
                }
            }
            PointerKind::Up => {
                let pressed = std::mem::take(&mut self.pressed);

                if pressed && contains(frame, event.location) && self.enabled() {
                    (self.action)();
                }

                EventResult::consumed()
            }
            _ => EventResult::NONE,
        }
    }

    fn key(&mut self, event: &KeyEvent) -> EventResult {
        let activates = matches!(event.key, Key::Space | Key::Enter);

        if event.kind != KeyKind::Down
            || !activates
            || event.modifiers != Modifiers::default()
            || !self.enabled()
        {
            return EventResult::NONE;
        }

        if !event.repeat {
            (self.action)();
        }

        EventResult::consumed()
    }

    fn focusable(&self) -> bool {
        self.enabled()
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.action = other.action.clone();
        self.environment = other.environment.clone();

        true
    }
}

/// The modifiers that give a view handlers of events. Each puts one handler around the view, so
/// the one that is added later is outside the one added earlier, and hears an event only when the
/// earlier one did not consume it.
#[crate::dot_helpers]
pub trait EventExt: IntoView + Sized {
    /// Pointer events, with locations from the top left corner of the view. Return whether the
    /// event is consumed: a consumed press captures the pointer.
    fn on_pointer(self, action: impl FnMut(&PointerEvent) -> bool + 'static) -> View {
        pointer_in(self, EventPhase::Bubble, action)
    }

    /// The same, heard before the handlers of the views inside this one.
    fn on_pointer_capture(self, action: impl FnMut(&PointerEvent) -> bool + 'static) -> View {
        pointer_in(self, EventPhase::Capture, action)
    }

    /// Wheel and touch pad scrolling, with locations from the top left corner of the view.
    fn on_scroll(self, action: impl FnMut(&ScrollEvent) -> bool + 'static) -> View {
        scroll_in(self, EventPhase::Bubble, action)
    }

    fn on_scroll_capture(self, action: impl FnMut(&ScrollEvent) -> bool + 'static) -> View {
        scroll_in(self, EventPhase::Capture, action)
    }

    /// Key presses and releases, while the view or something inside it has focus.
    fn on_key(self, action: impl FnMut(&KeyEvent) -> bool + 'static) -> View {
        key_in(self, EventPhase::Bubble, action)
    }

    fn on_key_capture(self, action: impl FnMut(&KeyEvent) -> bool + 'static) -> View {
        key_in(self, EventPhase::Capture, action)
    }

    /// Runs `action` for `command`, which a key that a [`Keymap`](crate::Keymap) has for it asks for, while the view or
    /// something inside it has focus. The innermost view that does a command is the one that does it.
    fn on_command(self, command: impl Into<String>, mut action: impl FnMut() + 'static) -> View {
        let own = command.into();

        self.on_commands(move |command| {
            let is_own = command == own;

            if is_own {
                action();
            }

            is_own
        })
    }

    /// The same for any command. Return whether it was done: if not, it goes on to what is around the view, and the key
    /// that asked for it to others.
    fn on_commands(self, action: impl FnMut(&str) -> bool + 'static) -> View {
        let action = callback::filter(action);

        handled(self, move |_| {
            handler_ref(CommandHandler {
                action: action.clone(),
            })
        })
    }

    /// What the [`KeyContext`](crate::KeyContext) of a binding knows the view by, with spaces between the words:
    /// `Pane right`.
    fn key_context(self, words: impl IntoProp<String>) -> View {
        let words = words.into_prop();

        handled(self, move |context| {
            handler_ref(KeyContextHandler {
                words: words.clone(),
                environment: context.environment().clone(),
            })
        })
    }

    /// With true, shortcuts with no modifiers work while one is in a view for text, as those of the normal mode of vim do.
    /// Elsewhere they always do, and where one types a letter is that letter. The innermost view that says so counts, and
    /// it has to be around the one with focus in the same window.
    fn plain_shortcuts(self, on: impl IntoProp<bool>) -> View {
        let on = on.into_prop();

        handled(self, move |context| {
            handler_ref(PlainShortcutsHandler {
                on: on.clone(),
                environment: context.environment().clone(),
            })
        })
    }

    /// Runs `action` each time `key` goes down, which it takes.
    fn on_key_press(self, key: impl Into<Key>, action: impl FnMut() + 'static) -> View {
        self.on_key(key_press(key.into(), action))
    }

    fn on_key_press_capture(self, key: impl Into<Key>, action: impl FnMut() + 'static) -> View {
        self.on_key_capture(key_press(key.into(), action))
    }

    /// Text typed while the view has focus. The view takes keyboard focus, and the platform's text
    /// input is on while it has it.
    fn on_text_input(self, action: impl FnMut(&TextInputEvent) -> bool + 'static) -> View {
        text_input_in(self, EventPhase::Bubble, action)
    }

    /// The same, heard before the views inside this one, which this one does not make focusable.
    fn on_text_input_capture(self, action: impl FnMut(&TextInputEvent) -> bool + 'static) -> View {
        text_input_in(self, EventPhase::Capture, action)
    }

    /// Runs `action` when the left button is pressed and released inside the view.
    fn on_click(self, action: impl FnMut(&ClickEvent) + 'static) -> View {
        self.on_click_with(action, |options| options)
    }

    /// Runs `action` for the clicks that `options` say.
    fn on_click_with(
        self,
        action: impl FnMut(&ClickEvent) + 'static,
        options: impl FnOnce(ClickOptions) -> ClickOptions,
    ) -> View {
        let options = options(ClickOptions::default());
        let action = callback::action_with(action);

        handled_marking(
            self,
            move |_| {
                handler_ref(ClickHandler {
                    action: action.clone(),
                    options,
                    pressed: false,
                })
            },
            mark_in_control,
        )
    }

    /// Runs `action` on the second click, and lets the first one go on to the views outside.
    fn on_double_click(self, action: impl FnMut(&ClickEvent) + 'static) -> View {
        self.on_click_with(action, |options| options.count(2))
    }

    /// Runs `action` on a click, or on Space or Enter with focus, while the view is enabled.
    fn on_activate(self, action: impl FnMut() + 'static) -> View {
        let action = callback::action(action);

        handled_marking(
            self,
            move |context: &LowerContext| {
                handler_ref(ActivateHandler {
                    action: action.clone(),
                    environment: context.environment().clone(),
                    pressed: false,
                })
            },
            mark_in_control,
        )
    }

    /// Tells `action` whether the pointer is over the view, after the hover delay.
    fn on_hover_change(self, action: impl FnMut(bool) + 'static) -> View {
        hovering(self, None, action)
    }

    /// Keeps `is_hovered` in step with whether the pointer is over the view, after the hover delay.
    fn hovered(self, is_hovered: impl IntoBinding<bool>) -> View {
        let binding = is_hovered.into_binding();

        handled(self, move |_| {
            handler_ref(HoverBindingHandler {
                binding,
                hovered: false,
            })
        })
    }

    /// Reports the pointer's local position while hovering over the view, and `None` when the
    /// pointer exits, without consuming clicks, drags, or other pointer events.
    fn on_hover_position(self, action: impl FnMut(Option<Point>) + 'static) -> View {
        let action = callback::action_of(action);

        handled(self, move |_| {
            handler_ref(HoverPositionHandler {
                action: action.clone(),
                last_position: None,
            })
        })
    }

    /// Runs `action` as the pointer enters the view, without the hover delay.
    fn on_pointer_enter(self, mut action: impl FnMut() + 'static) -> View {
        hovering(self, Some(HoverDelay::default()), move |inside| {
            if inside {
                action();
            }
        })
    }

    /// Runs `action` as the pointer leaves the view, without the hover delay.
    fn on_pointer_leave(self, mut action: impl FnMut() + 'static) -> View {
        hovering(self, Some(HoverDelay::default()), move |inside| {
            if !inside {
                action();
            }
        })
    }

    /// How long the pointer rests on the views inside, and the handler of this view if it is
    /// given before, for them to hear that it entered or left. Without it, they hear at once.
    fn hover_delay(self, delay: HoverDelay) -> View {
        self.environment::<HoverDelayKey>(delay)
    }

    /// The same, with the delay that `delay` makes of the default: `.hover_delay(enter: 0.4)` in `elg!`.
    fn hover_delay_with(self, delay: impl FnOnce(HoverDelay) -> HoverDelay) -> View {
        self.hover_delay(delay(HoverDelay::default()))
    }

    /// Whether the view can take keyboard focus. With false, neither can anything inside it.
    fn focusable(self, focusable: bool) -> View {
        handled(self, move |_| handler_ref(FocusableHandler { focusable }))
    }

    /// Follows whether keyboard focus is inside the view: `is_focused` is set to true when it
    /// moves in and to false when it moves out, and setting it to true puts focus on the first
    /// view inside that can take it, with the focus ring, and to false takes focus away. The view
    /// is a stop of its own only when nothing inside it is. It does nothing where the window has
    /// no focus.
    fn focused(self, is_focused: Binding<bool>) -> View {
        View::new(FocusedNode {
            content: self.into_view(),
            is_focused,
        })
    }

    /// A view with a handler of your own, made for each mount.
    fn with_handler<H: EventHandler + 'static>(self, make: impl Fn() -> H + 'static) -> View {
        handled(self, move |_| handler_ref(make()))
    }

    /// With true, pressing on the view moves the window.
    fn window_drag_area(self, enabled: bool) -> View {
        handled(self, move |_| handler_ref(WindowDragHandler { enabled }))
    }

    /// The shape of the pointer over the view.
    fn pointer_style(self, style: impl IntoProp<PointerStyle>) -> View {
        let style = style.into_prop();
        let content = self.into_view();
        let given = content.is_text();
        let make = move |context: &LowerContext| {
            handler_ref(PointerStyleHandler {
                style: style.clone(),
                environment: context.environment().clone(),
            })
        };

        // A `Text` that is given a shape keeps it, where a selectable one would have its own.
        if given {
            handled_marking(content, make, mark_pointer_style_given)
        } else {
            handled(content, make)
        }
    }

    /// Recognizes `gesture` on the view: it watches the presses on it and takes one over when it
    /// recognizes it.
    fn recognize(self, gesture: impl Gesture) -> View {
        self.recognize_with(gesture, |options| options)
    }

    /// The same, saying how the gesture competes with others for a press, which a drag or a long
    /// press may be asked and the others ignore.
    fn recognize_with(
        self,
        gesture: impl Gesture,
        options: impl FnOnce(GestureOptions) -> GestureOptions,
    ) -> View {
        let options = options(GestureOptions::default());
        handled(self, move |_| gesture.handler(options))
    }

    /// Runs `action` as the pointer drags over the view, from the first 4 points.
    fn on_drag(self, action: impl FnMut(&DragEvent) + 'static) -> View {
        self.recognize(DragGesture::new().on_changed(action))
    }

    /// Runs `action` when a press on the view has been held for half a second.
    fn on_long_press(self, action: impl FnMut() + 'static) -> View {
        self.recognize(LongPressGesture::new(action))
    }

    /// Runs `action` as a pinch over the view goes on.
    fn on_magnify(self, action: impl FnMut(&MagnifyEvent) + 'static) -> View {
        self.recognize(MagnifyGesture::new().on_changed(action))
    }

    /// Runs `action` as a twist over the view goes on.
    fn on_rotate(self, action: impl FnMut(&RotateEvent) + 'static) -> View {
        self.recognize(RotateGesture::new().on_changed(action))
    }

    /// Runs `action` with where the pointer is when two fingers tap twice.
    fn on_two_finger_double_tap(self, action: impl FnMut(Point) + 'static) -> View {
        self.recognize(TwoFingerDoubleTapGesture::new(action))
    }

    /// With true, the view and what is inside it hear no presses, keys or text, and keyboard
    /// focus leaves them.
    fn disabled(self, disabled: impl IntoProp<bool>) -> View {
        self.environment::<DisabledKey>(disabled)
    }
}

fn pointer_in(
    view: impl IntoView,
    phase: EventPhase,
    action: impl FnMut(&PointerEvent) -> bool + 'static,
) -> View {
    let action = callback::filter(action);

    handled(view, move |_| {
        handler_ref(PointerHandler {
            action: action.clone(),
            phase,
        })
    })
}

fn scroll_in(
    view: impl IntoView,
    phase: EventPhase,
    action: impl FnMut(&ScrollEvent) -> bool + 'static,
) -> View {
    let action = callback::filter(action);

    handled(view, move |_| {
        handler_ref(ScrollHandler {
            action: action.clone(),
            phase,
        })
    })
}

fn key_in(
    view: impl IntoView,
    phase: EventPhase,
    action: impl FnMut(&KeyEvent) -> bool + 'static,
) -> View {
    let action = callback::filter(action);

    handled(view, move |_| {
        handler_ref(KeyHandler {
            action: action.clone(),
            phase,
        })
    })
}

fn text_input_in(
    view: impl IntoView,
    phase: EventPhase,
    action: impl FnMut(&TextInputEvent) -> bool + 'static,
) -> View {
    let action = callback::filter(action);

    handled(view, move |_| {
        handler_ref(TextInputHandler {
            action: action.clone(),
            phase,
        })
    })
}

fn hovering(
    view: impl IntoView,
    delay: Option<HoverDelay>,
    action: impl FnMut(bool) + 'static,
) -> View {
    let action = callback::action_of(action);

    handled(view, move |_| {
        handler_ref(HoverHandler {
            action: action.clone(),
            delay,
        })
    })
}

struct FocusedShared {
    binding: Cell<Binding<bool>>,
    swapped: State<u64>,
}

struct FocusedNode {
    content: View,
    is_focused: Binding<bool>,
}

impl ViewNode for FocusedNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let focus = untrack(|| Ring::focus_of(context.environment()));
        let id = context.tree().insert(EventElement {
            binding: EventBinding {
                handler: handler_ref(FocusScopeHandler),
                enabled: true,
                filtered: true,
                environment: context.environment().clone(),
            },
            focus: focus
                .clone()
                .map(|focus| (focus, untrack(|| Ring::of(context.environment())))),
        });

        if focus.is_some() {
            context.bind_as(
                id,
                "ring",
                Ring::prop(),
                |element: &mut EventElement, ring| match &mut element.focus {
                    Some((_, current)) if *current != ring => {
                        *current = ring;

                        Change::Paint
                    }
                    _ => Change::None,
                },
            );
        }

        context.bind_as(
            id,
            "enabled",
            Prop::from_environment(|environment| !environment.get::<DisabledKey>()),
            |element: &mut EventElement, enabled| {
                element.binding.enabled = enabled;

                Change::None
            },
        );

        crate::view::update::watch_owned_children(context, id);

        let content = self.content.lower_owned(context);

        context.tree().attach(id, content);

        let shared = Rc::new(FocusedShared {
            binding: Cell::new(self.is_focused),
            swapped: State::new(0),
        });

        context.tree().keep_binding(id, "focused", shared.clone());
        follow_focus(context, id, shared);

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<FocusedNode>())
        else {
            return false;
        };

        let Some(shared) = context
            .tree()
            .binding(id, "focused")
            .and_then(|shared| shared.downcast::<FocusedShared>().ok())
        else {
            return false;
        };

        let new_focus = untrack(|| Ring::focus_of(context.environment()));
        let matched = context
            .tree()
            .with_kind_mut(id, |element: &mut EventElement| {
                if element.focus.is_some() != new_focus.is_some() {
                    return false;
                }

                element.binding.environment = context.environment().clone();
                if let (Some((current_focus, _)), Some(next_focus)) =
                    (&mut element.focus, new_focus.clone())
                {
                    *current_focus = next_focus;
                }

                true
            })
            .unwrap_or(false);

        if !matched {
            return false;
        }

        let mut ok = true;

        if new_focus.is_some() {
            ok &= context.rebind::<EventElement, Ring>(id, "ring", Ring::prop());
        }
        ok &= context.rebind::<EventElement, bool>(
            id,
            "enabled",
            Prop::from_environment(|environment| !environment.get::<DisabledKey>()),
        );

        if !ok {
            return false;
        }

        shared.binding.set(self.is_focused);
        shared.swapped.set(shared.swapped.peek() + 1);

        crate::view::update::update_only_child(&self.content, &old.content, id, context)
    }
}

/// Ties `shared.binding` to whether focus is inside the element, both ways.
fn follow_focus(context: &LowerContext, id: ElementId, shared: Rc<FocusedShared>) {
    let Some(focus) = untrack(|| context.environment().get::<FocusKey>()) else {
        return;
    };
    let tree = context.tree().downgrade();
    let watch_shared = shared.clone();

    focus.watch(id, move |within| watch_shared.binding.get().set(within));

    // The focus manager has the new focus before it says so, so the write that a change of focus
    // makes finds nothing to do here.
    effect(move || {
        shared.swapped.get();

        let wanted = shared.binding.get().get();
        let within = focus.contains_focus(id);

        if wanted == within {
            return;
        }

        if !wanted {
            focus.focus(None, false, false);
        } else if let Some(target) = focus.first_focusable(id) {
            focus.focus(Some(target), true, false);
        } else {
            return;
        }

        if let Some(tree) = tree.upgrade() {
            tree.invalidate_paint(id);
        }
    });
}

/// What `on_key_press` runs for a key.
fn key_press(
    key: Key,
    mut action: impl FnMut() + 'static,
) -> impl FnMut(&KeyEvent) -> bool + 'static {
    move |event| {
        if event.kind != KeyKind::Down || event.key != key {
            return false;
        }

        action();

        true
    }
}

impl<V: IntoView> EventExt for V {}

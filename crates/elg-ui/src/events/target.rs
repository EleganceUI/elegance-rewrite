//! An element's handler as the dispatcher uses it, with what a disabled view still hears.

use crate::environment::EnvironmentValues;
use crate::events::event_element::HoverDelayKey;
use crate::events::{
    EventHandler, EventPhase, EventResult, FocusRole, GestureRecognizer, HoverDelay, KeyEvent,
    MagnifyEvent, PointerEvent, PointerKind, PointerStyle, RotateEvent, ScrollEvent,
    TextInputEvent,
};
use crate::tree::ElementId;
use elg_geometry::{Point, Rect};
use elg_reactive::untrack;
use std::cell::RefCell;
use std::rc::Rc;

/// A handler shared between the element that has it and the dispatcher, which calls it outside any
/// borrow of the tree.
pub(crate) type HandlerRef = Rc<RefCell<dyn EventHandler>>;

/// What an element with a handler gives the dispatcher.
#[derive(Clone)]
pub struct EventBinding {
    pub(crate) handler: HandlerRef,
    pub(crate) enabled: bool,
    /// A disabled element's handler hears only hover, cancel, scrolling and the loss of focus; the
    /// handler of a control that is its own element is given everything, and says what a disabled
    /// control does with it.
    pub(crate) filtered: bool,
    /// Where the element is: its hover delay is read there unless its handler has its own.
    pub(crate) environment: EnvironmentValues,
}

/// One element's handler, as it is now. While the view is disabled it hears hover, the end of a
/// press, scrolling and the loss of focus, and nothing else: its presses go on to the handlers
/// outside it.
///
/// It keeps the handler as it was when it was made, so it can still be used after the element is
/// gone.
#[derive(Clone)]
pub struct EventTarget {
    id: ElementId,
    binding: EventBinding,
}

impl PartialEq for EventTarget {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl EventTarget {
    pub(crate) fn new(id: ElementId, binding: EventBinding) -> Self {
        Self { id, binding }
    }

    pub fn id(&self) -> ElementId {
        self.id
    }

    pub fn enabled(&self) -> bool {
        self.binding.enabled
    }

    /// Runs `f` on the handler. A handler that is already running, which only happens when it was
    /// called from itself, hears nothing more.
    fn with<R: Default>(&self, f: impl FnOnce(&mut dyn EventHandler) -> R) -> R {
        match self.binding.handler.try_borrow_mut() {
            Ok(mut handler) => f(&mut *handler),
            Err(_) => R::default(),
        }
    }

    /// Runs `f` on the handler as it is, whether the view is disabled or not.
    pub(crate) fn with_real<R: Default>(&self, f: impl FnOnce(&mut dyn EventHandler) -> R) -> R {
        self.with(f)
    }

    /// Runs `f` on the gesture recognizer the handler is, when the view is enabled.
    pub(crate) fn with_recognizer<R>(
        &self,
        f: impl FnOnce(&mut dyn GestureRecognizer) -> R,
    ) -> Option<R> {
        if self.binding.enabled {
            self.with_real_recognizer(f)
        } else {
            None
        }
    }

    /// The same, whether the view is disabled or not.
    pub(crate) fn with_real_recognizer<R>(
        &self,
        f: impl FnOnce(&mut dyn GestureRecognizer) -> R,
    ) -> Option<R> {
        let mut handler = self.binding.handler.try_borrow_mut().ok()?;

        handler.recognizer().map(f)
    }

    fn while_enabled<R: Default>(&self, f: impl FnOnce(&mut dyn EventHandler) -> R) -> R {
        if self.binding.enabled || !self.binding.filtered {
            self.with(f)
        } else {
            R::default()
        }
    }

    pub fn pointer(&self, event: &PointerEvent, frame: Rect) -> EventResult {
        let passes = matches!(event.kind, PointerKind::Hover | PointerKind::Cancel);

        if self.binding.enabled || !self.binding.filtered || passes {
            self.with(|handler| handler.pointer(event, frame))
        } else {
            EventResult::NONE
        }
    }

    pub fn hover(&self, inside: bool) -> EventResult {
        self.with(|handler| handler.hover(inside))
    }

    pub fn scroll(&self, event: &ScrollEvent, frame: Rect) -> EventResult {
        self.with(|handler| handler.scroll(event, frame))
    }

    pub fn focus(&self, focused: bool) -> EventResult {
        self.with(|handler| handler.focus(focused))
    }

    pub fn key(&self, event: &KeyEvent) -> EventResult {
        self.while_enabled(|handler| handler.key(event))
    }

    /// Does a command of the keymap.
    pub fn command(&self, command: &str) -> EventResult {
        self.while_enabled(|handler| handler.command(command))
    }

    pub(crate) fn key_context(&self) -> Option<String> {
        self.with(|handler| handler.key_context())
    }

    pub(crate) fn plain_shortcuts(&self) -> Option<bool> {
        self.with(|handler| handler.plain_shortcuts())
    }

    pub fn text_input(&self, event: &TextInputEvent) -> EventResult {
        self.while_enabled(|handler| handler.text_input(event))
    }

    pub fn magnify(&self, event: &MagnifyEvent) -> EventResult {
        self.while_enabled(|handler| handler.magnify(event))
    }

    pub fn rotate(&self, event: &RotateEvent) -> EventResult {
        self.while_enabled(|handler| handler.rotate(event))
    }

    pub fn two_finger_double_tap(&self, location: Point) -> EventResult {
        self.while_enabled(|handler| handler.two_finger_double_tap(location))
    }

    pub fn pointer_style(&self, location: Point) -> PointerStyle {
        if self.binding.enabled {
            self.with(|handler| handler.pointer_style(location))
        } else {
            PointerStyle::Automatic
        }
    }

    pub fn focusable(&self) -> bool {
        self.binding.enabled && self.with(|handler| handler.focusable())
    }

    pub fn secure_text_input(&self) -> bool {
        self.with(|handler| handler.secure_text_input())
    }

    pub fn text_input_area(&self) -> Option<(Rect, f32)> {
        self.with(|handler| handler.text_input_area())
    }

    pub fn accepts_text_input(&self) -> bool {
        self.binding.enabled && self.with(|handler| handler.accepts_text_input())
    }

    pub fn phase(&self) -> EventPhase {
        self.with(|handler| handler.phase())
    }

    /// How the element takes part in keyboard focus. A disabled view that takes focus out of
    /// what is inside it still does.
    pub fn focus_role(&self) -> FocusRole {
        self.with(|handler| handler.focus_role())
    }

    pub fn covers_frame(&self) -> bool {
        self.with(|handler| handler.covers_frame())
    }

    pub fn drags_window(&self) -> bool {
        self.with(|handler| handler.drags_window())
    }

    pub(crate) fn drop_binding(&self) -> Option<crate::events::drop::DropBinding> {
        self.with(|handler| handler.drop_binding())
    }

    pub(crate) fn take_drag_start(&self) -> Option<crate::events::drag_drop::DragStart> {
        self.with(|handler| handler.take_drag_start())
    }

    pub(crate) fn drop_destination_binding(
        &self,
    ) -> Option<crate::events::drag_drop::DropDestinationBinding> {
        if self.binding.enabled {
            self.with(|handler| handler.drop_destination_binding())
        } else {
            None
        }
    }

    pub(crate) fn is_context_menu(&self) -> bool {
        self.binding.enabled
            && self.with(|handler| crate::menus::menu::is_context_menu_handler(handler))
    }

    /// The delay before this handler hears hover changes: its own, or the environment's.
    pub fn hover_delay(&self) -> HoverDelay {
        let own = self.with(|handler| handler.hover_delay());

        own.unwrap_or_else(|| untrack(|| self.binding.environment.get::<HoverDelayKey>()))
    }
}

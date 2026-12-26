//! Routes the pointer, keys and text of one window to the handlers of its views.
//!
//! The dispatcher holds the handlers it is in the middle of using, with the ids of their elements,
//! and not the elements: what it holds can go from the tree at any time, and is let go of, with a
//! cancel for what had begun, the next time the dispatcher is used.

use crate::events::focus::{FocusManager, can_have_focus, is_stop};
use crate::events::target::EventTarget;
use crate::events::{
    EventPhase, EventResult, FocusRole, GesturePriority, KeyEvent, KeyKind, MagnifyEvent,
    PointerEvent, PointerKind, PointerStyle, RotateEvent, ScrollEvent, TextInputEvent,
};
use crate::floating::opened_from::OpenedFrom;
use crate::keymap::Keymap;
use crate::tree::{ElementId, TreeRef};
use elg_core::{AppCode, report_app_exception, run_app_code, seconds_now};
use elg_geometry::{Point, Rect};
use elg_platform::{
    DropEvent, GesturePhase, InputEvent, Key, Modifiers, PointerButton, PointerSource,
    primary_modifier,
};
use elg_reactive::DeferEffects;
use std::panic::{AssertUnwindSafe, catch_unwind};

mod drag;
mod drops;
mod hover;
mod in_app_drag;
mod keys;
mod press;
mod route;
mod shortcuts;

pub use shortcuts::KeyTaken;

/// A handler the pointer is over, or that still has to hear that it left.
struct Hover {
    target: EventTarget,
    /// The pointer is over it now.
    over: bool,
    /// What its handler was last told.
    reported: bool,
    /// When to tell it `over`.
    due: Option<f64>,
}

/// A gesture that recognizes alongside whatever has the press: it never takes it, and once it
/// recognizes it, gets the rest of the press beside whatever has it.
struct Companion {
    target: EventTarget,
    active: bool,
}

/// The input of one window, as it reaches the views in it.
///
/// Each method that takes an event says whether the window needs a new frame. Handlers run while
/// effects are held back, and elements they remove go when the method is over: what they change
/// shows from the next time effects run.
pub struct EventDispatcher {
    tree: TreeRef,
    root: ElementId,
    focus: FocusManager,
    consumed: bool,
    /// Who took the last key.
    key_taken: KeyTaken,
    keymap: Option<Keymap>,
    /// When a sequence of keys that began in this window has waited long enough.
    sequence_until: Option<f64>,
    /// What the popup that the window is was opened from.
    opened_from: Option<OpenedFrom>,
    /// Outermost first.
    hovers: Vec<Hover>,
    captured: Option<EventTarget>,
    /// The pointer button that holds `captured`, so releasing another button does not drop capture.
    captured_button: Option<PointerButton>,
    /// Gestures around the captor may take its press.
    captured_cancellable: bool,
    /// A handler threw during this press: the rest of it goes to no handler.
    press_dead: bool,
    /// A touch press is waiting for release before moving focus or clearing text selection,
    /// so a touch scroll does not focus fields or pop up a soft keyboard. Stores touchdown location.
    pending_touch_down: Option<Point>,
    /// The pointer button currently tracked by `watchers` and `companions`.
    gesture_button: Option<PointerButton>,
    /// Gesture recognizers watching the press that is down: high priority first, and each group
    /// innermost first.
    watchers: Vec<EventTarget>,
    /// Gestures that go along with the press without taking it.
    companions: Vec<Companion>,
    last_location: Point,
    pointer_inside: bool,
    /// Up and Down, Home and End move focus, as in menus.
    menu_navigation: bool,
    /// Where scrolling stays until it pauses: with the view that took its first event.
    wheel_latched: Option<EventTarget>,
    /// The scroll that is latched came in phases.
    wheel_phased: bool,
    last_wheel: f64,
    last_wheel_location: Point,
    /// Pinches and twists stay with the view that took their beginning.
    magnify_latched: Option<EventTarget>,
    rotate_latched: Option<EventTarget>,
    magnify_scale: f32,
    rotate_degrees: f32,
    /// What the window's selected text asked to have on the clipboard, until it is taken.
    copied: Option<String>,
    /// The drag from outside the app that is over the window.
    dropping: DropSession,
    /// The in-app drag session that is active in this window, if any.
    in_app_drag: Option<in_app_drag::InAppDragSession>,
}

/// What is dragged over the window from outside, and the view it would land on.
#[derive(Default)]
struct DropSession {
    files: Vec<std::path::PathBuf>,
    text: Option<String>,
    location: Point,
    target: Option<(ElementId, crate::events::drop::DropBinding)>,
}

/// Tells the gesture that watched a press, whether the view is disabled or not, that it is over.
fn reset(target: &EventTarget) {
    target.with_real_recognizer(|recognizer| recognizer.reset());
}

/// How long a wheel gesture goes on without events.
const WHEEL_PAUSE: f64 = 0.5;
/// The pointer moving this far, this long after the wheel, ends the wheel gesture.
const WHEEL_MOVE_GRACE: f64 = 0.1;
const WHEEL_MOVE_SLOP: f32 = 4.0;

impl EventDispatcher {
    pub fn new(tree: &TreeRef, root: ElementId, focus: FocusManager) -> Self {
        focus.set_root(root);

        Self {
            tree: tree.clone(),
            root,
            focus,
            consumed: false,
            key_taken: KeyTaken::default(),
            keymap: None,
            sequence_until: None,
            opened_from: None,
            hovers: Vec::new(),
            captured: None,
            captured_button: None,
            captured_cancellable: false,
            press_dead: false,
            pending_touch_down: None,
            gesture_button: None,
            watchers: Vec::new(),
            companions: Vec::new(),
            last_location: Point::default(),
            pointer_inside: false,
            menu_navigation: false,
            wheel_latched: None,
            wheel_phased: false,
            last_wheel: 0.0,
            last_wheel_location: Point::default(),
            magnify_latched: None,
            rotate_latched: None,
            magnify_scale: 1.0,
            rotate_degrees: 0.0,
            copied: None,
            dropping: DropSession::default(),
            in_app_drag: None,
        }
    }

    /// The text to put on the clipboard that keys have asked for since this was last called.
    pub fn take_copied(&mut self) -> Option<String> {
        self.copied.take()
    }

    pub fn focus(&self) -> &FocusManager {
        &self.focus
    }

    /// Whether the event of the last call that takes one was handled: a handler took it, or the
    /// dispatcher acted on it itself. False when nothing heard it. A call a handler threw in
    /// counts as handled.
    pub fn consumed(&self) -> bool {
        self.consumed
    }

    /// Whether the pointer is over the window.
    pub fn pointer_inside(&self) -> bool {
        self.pointer_inside
    }

    /// The shape of the pointer where it is: that of the innermost view under it with one, or
    /// along the view a press is captured by while it is.
    pub fn pointer_style(&self) -> PointerStyle {
        if let Some(drag) = &self.in_app_drag {
            return if drag.target.is_some() {
                PointerStyle::Move
            } else {
                PointerStyle::NotAllowed
            };
        }

        let targets = match &self.captured {
            Some(captor) => self.chain_to(captor.id()),
            None => self.path_at(self.last_location),
        };

        targets
            .iter()
            .rev()
            .map(|target| {
                let mut style = PointerStyle::Automatic;
                run_app_code(AppCode::EventHandler, || {
                    style = target.pointer_style(self.last_location);
                });
                style
            })
            .find(|style| *style != PointerStyle::Automatic)
            .unwrap_or(PointerStyle::Arrow)
    }

    /// Whether pressing at `location` moves the window: the innermost handler there is a window
    /// drag area.
    pub fn drags_window_at(&self, location: Point) -> bool {
        self.path_at(location)
            .last()
            .is_some_and(EventTarget::drags_window)
    }

    /// Disjoint rectangles in window points where pressing moves the window.
    pub fn drag_areas(&self) -> Vec<Rect> {
        drag::collect(&self.tree, self.root)
    }

    /// When the next change of hover is due, on the clock of [`seconds_now`].
    pub fn next_deadline(&self) -> Option<f64> {
        let gestures = self
            .watchers
            .iter()
            .chain(self.companions.iter().map(|companion| &companion.target))
            .filter_map(|target| target.with_recognizer(|recognizer| recognizer.deadline()))
            .flatten();

        self.hovers
            .iter()
            .filter_map(|hover| hover.due)
            .chain(gestures)
            .chain(self.sequence_until)
            .min_by(f64::total_cmp)
    }

    /// The pointer moved over the window.
    pub fn pointer_moved(&mut self, location: Point) -> bool {
        self.pointer_moved_with(location, Modifiers::default())
    }

    /// The pointer moved while the keys of `modifiers` were held.
    pub fn pointer_moved_with(&mut self, location: Point, modifiers: Modifiers) -> bool {
        self.pointer_moved_with_source(location, modifiers, PointerSource::Mouse)
    }

    /// The pointer of `source` moved while the keys of `modifiers` were held.
    pub fn pointer_moved_with_source(
        &mut self,
        location: Point,
        modifiers: Modifiers,
        source: PointerSource,
    ) -> bool {
        elg_core::elg_zone!("pointer moved");

        self.entry(self.in_press(), |this| {
            this.moved(location, modifiers, source)
        })
    }

    /// A button of the pointer went down or up. Clicks are counted by the platform.
    pub fn pointer_button(
        &mut self,
        kind: PointerKind,
        location: Point,
        button: PointerButton,
        click_count: u32,
        modifiers: Modifiers,
    ) -> bool {
        self.pointer_button_with_source(
            kind,
            location,
            button,
            click_count,
            modifiers,
            PointerSource::Mouse,
        )
    }

    /// A button of the pointer of `source` went down or up. Clicks are counted by the platform.
    pub fn pointer_button_with_source(
        &mut self,
        kind: PointerKind,
        location: Point,
        button: PointerButton,
        click_count: u32,
        modifiers: Modifiers,
        source: PointerSource,
    ) -> bool {
        self.entry(true, |this| {
            let mut event = PointerEvent::new(kind, location);

            event.button = button;
            event.click_count = click_count;
            event.modifiers = modifiers;
            event.source = source;

            if kind == PointerKind::Down {
                this.forget_sequence();
            }

            this.button(event)
        })
    }

    /// The active pointer press was cancelled by the system without a release.
    pub fn pointer_cancel(
        &mut self,
        location: Point,
        button: PointerButton,
        source: PointerSource,
    ) -> bool {
        self.entry(true, |this| this.cancel(location, button, source))
    }

    /// The pointer left the window. A press that is going on keeps the pointer.
    pub fn pointer_left(&mut self) -> bool {
        self.entry(false, |this| {
            this.pointer_inside = false;

            let hover = this.update_hover(&[], false);
            let drag = this.untarget_in_app_drag();

            hover | drag
        })
    }

    /// Up and Down move focus like Tab and Shift+Tab, and Home and End go to the first and last
    /// stop, for the keys that nothing took: for menus.
    pub fn set_menu_navigation(&mut self, enabled: bool) {
        self.menu_navigation = enabled;
    }

    /// Says that the window is a popup that was opened from a view of another.
    pub fn set_opened_from(&mut self, opened_from: Option<OpenedFrom>) {
        self.opened_from = opened_from;
    }

    /// A key went down or up. It goes to the view that has focus and then to the views around
    /// it; with no focus, to the root of the window alone. Then the window copies selected text with it or moves in a
    /// menu.
    ///
    /// From a popover it goes on to what is around the view that opened it, in its window, and from there on as if the
    /// popover were in there. A menu and a sheet keep it. Then it goes to what is around the root. What nothing takes,
    /// Tab moves focus with.
    ///
    /// The shortcuts of the keymap come along: each has its turn after the view that its context fits, those that are for
    /// everywhere come before what is around the root, and what is behind a menu has its shortcuts too.
    pub fn key(&mut self, event: KeyEvent) -> bool {
        elg_core::elg_zone!("key");

        self.entry(false, |this| this.key_now(&event))
    }

    /// Text typed, or composed by an input method. It goes to the view that has focus and the
    /// views around it, and is dropped when nothing has focus.
    pub fn text_input(&mut self, event: &TextInputEvent) -> bool {
        self.entry(false, |this| this.text_now(event))
    }

    /// The wheel or a touch pad scrolled, with the location in the window.
    pub fn scroll(&mut self, event: ScrollEvent) -> bool {
        elg_core::elg_zone!("scroll");

        self.entry(false, |this| this.scroll_now(event))
    }

    /// A pinch. Its `scale` is worked out here, from the deltas since it began.
    pub fn magnify(&mut self, event: MagnifyEvent) -> bool {
        self.entry(false, |this| this.magnify_now(event))
    }

    /// A twist. Its `degrees` are worked out here, from the deltas since it began.
    pub fn rotate(&mut self, event: RotateEvent) -> bool {
        self.entry(false, |this| this.rotate_now(event))
    }

    /// A tap of two fingers, twice.
    pub fn two_finger_double_tap(&mut self, location: Point) -> bool {
        self.entry(false, |this| this.double_tap_now(location))
    }

    /// Gives the dispatcher what the platform says the user did.
    pub fn input(&mut self, event: &InputEvent) -> bool {
        match event {
            InputEvent::PointerMoved {
                position,
                modifiers,
                source,
            } => self.pointer_moved_with_source(
                Point::new(position.0, position.1),
                *modifiers,
                *source,
            ),
            InputEvent::PointerButton {
                pressed,
                position,
                button,
                clicks,
                modifiers,
                source,
            } => {
                let kind = if *pressed {
                    PointerKind::Down
                } else {
                    PointerKind::Up
                };

                self.pointer_button_with_source(
                    kind,
                    Point::new(position.0, position.1),
                    *button,
                    *clicks,
                    *modifiers,
                    *source,
                )
            }
            InputEvent::PointerCancel {
                position,
                button,
                source,
            } => self.pointer_cancel(Point::new(position.0, position.1), *button, *source),
            InputEvent::PointerLeft => self.pointer_left(),
            InputEvent::Drop(event) => self.entry(false, |this| this.drop_event(event)),
            InputEvent::Scroll {
                position,
                dx,
                dy,
                precise,
                phase,
                momentum,
                time,
                modifiers,
            } => {
                let mut scroll = ScrollEvent::new(Point::new(position.0, position.1), *dx, *dy);

                scroll.precise = *precise;
                scroll.phase = *phase;
                scroll.momentum = *momentum;
                scroll.time = *time;
                scroll.modifiers = *modifiers;

                self.scroll(scroll)
            }
            InputEvent::Magnify {
                position,
                amount,
                phase,
            } => self.magnify(MagnifyEvent {
                location: Point::new(position.0, position.1),
                scale: 1.0,
                delta: 1.0 + amount,
                phase: *phase,
            }),
            InputEvent::Rotate {
                position,
                degrees,
                phase,
            } => self.rotate(RotateEvent {
                location: Point::new(position.0, position.1),
                degrees: 0.0,
                delta: *degrees,
                phase: *phase,
            }),
            InputEvent::Key {
                pressed,
                key,
                modifiers,
                repeat,
            } => {
                let kind = if *pressed { KeyKind::Down } else { KeyKind::Up };
                let mut event = KeyEvent::new(kind, *key);

                event.modifiers = *modifiers;
                event.repeat = *repeat;

                self.key(event)
            }
            InputEvent::TextCommit(text) => self.text_input(&TextInputEvent::Commit(text.clone())),
            InputEvent::TextComposition { text, cursor } => {
                self.text_input(&TextInputEvent::Composition {
                    text: text.clone(),
                    cursor: *cursor,
                })
            }
        }
    }

    /// Tells the handlers whose hover delay has passed.
    pub fn tick(&mut self) -> bool {
        self.entry(self.in_press(), Self::tick_now)
    }

    /// After elements were added or removed: lets go of what has gone, and looks again at what
    /// is under the pointer.
    pub fn revalidate(&mut self) -> bool {
        self.entry(false, Self::hover_again)
    }

    /// Ends the press of views that became disabled, and takes focus from a view that cannot have
    /// it any more. Every other call does this first; this is for when no event comes, as when a
    /// timer disabled a view.
    pub fn release_disabled(&mut self) -> bool {
        self.entry(self.in_press(), Self::release_disabled_now)
    }

    /// Runs the work of an entry point: effects wait, elements are not removed, what has gone
    /// from the tree is let go of first, and a handler that panics ends the event.
    fn entry(&mut self, press: bool, work: impl FnOnce(&mut Self) -> bool) -> bool {
        let _defer = DeferEffects::new();
        let _dispatch = self.tree.begin_dispatch();

        self.guarded(press, |this| {
            // What has gone, and what became disabled since the last event, lets go before this
            // one is delivered.
            let mut redraw = this.end_gone();

            redraw |= this.release_disabled_now();

            work(this) | redraw
        })
    }

    /// Runs `work`. A handler that panics ends the event there: the panic is reported, as that of
    /// an event handler, and the event counts as handled, so that nothing else is done for it. If
    /// it happened in a press, the press ends too. Outside an app run the panic goes on to the
    /// caller after that.
    fn guarded(&mut self, press: bool, work: impl FnOnce(&mut Self) -> bool) -> bool {
        self.consumed = false;
        self.key_taken = KeyTaken::default();

        match catch_unwind(AssertUnwindSafe(|| work(self))) {
            Ok(redraw) => redraw,
            Err(payload) => {
                if press {
                    self.end_press();
                }

                self.consumed = true;

                report_app_exception(elg_core::AppException::new(payload), AppCode::EventHandler);

                true
            }
        }
    }

    /// The elements of the path that have handlers, outermost first, for a point.
    fn path_at(&self, location: Point) -> Vec<EventTarget> {
        self.targets(&self.tree.hit_test(self.root, location))
    }

    /// The handlers that a scroll or a pinch at `location` goes to, outermost first.
    fn scroll_path_at(&self, location: Point) -> Vec<EventTarget> {
        self.targets(&self.tree.hit_test_scroll(self.root, location))
    }

    /// The handlers of what is around the root, which hear of everything in the window whether a view is hit or not,
    /// and then those of `elements`.
    fn targets(&self, elements: &[ElementId]) -> Vec<EventTarget> {
        let around = self.tree.parent(self.root);
        let mut path = around.map(|id| self.chain_to(id)).unwrap_or_default();

        path.extend(elements.iter().filter_map(|id| self.tree.event_target(*id)));

        path
    }

    /// The handlers of the element and of what is above it, outermost first.
    fn chain_to(&self, id: ElementId) -> Vec<EventTarget> {
        let mut chain = Vec::new();
        let mut next = Some(id);

        while let Some(id) = next {
            chain.extend(self.tree.event_target(id));
            next = self.tree.parent(id);
        }

        chain.reverse();

        chain
    }

    /// The target as it is now, or as it was if its element has gone.
    fn fresh(&self, target: &EventTarget) -> EventTarget {
        self.tree
            .event_target(target.id())
            .unwrap_or_else(|| target.clone())
    }

    /// The event as the element sees it: where the element was laid out, which differs from where
    /// it is drawn and hit below what was offset.
    fn local(&self, event: &PointerEvent, target: &EventTarget) -> PointerEvent {
        let shift = self.tree.drawn_shift(target.id());

        PointerEvent {
            location: Point::new(event.location.x - shift.x, event.location.y - shift.y),
            ..*event
        }
    }

    fn frame_of(&self, target: &EventTarget) -> Rect {
        self.tree.frame(target.id()).unwrap_or_default()
    }

    /// Gives `event` to the handler, in the coordinates it was laid out in. A handler that asks
    /// for a redraw changed what its element draws.
    fn deliver(&self, event: &PointerEvent, target: &EventTarget) -> EventResult {
        let result = target.pointer(&self.local(event, target), self.frame_of(target));

        self.drawn(target, result)
    }

    fn drawn(&self, target: &EventTarget, result: EventResult) -> EventResult {
        if result.redraw {
            self.tree.invalidate_paint(target.id());
        }

        result
    }
}

/// The gestures of two fingers that are followed from their beginning.
#[derive(Clone, Copy)]
enum GestureKind {
    Magnify,
    Rotate,
}

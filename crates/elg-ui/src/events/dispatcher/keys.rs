//! Keys, text, the wheel and the gestures of two fingers.

use super::route::{KeyPlace, KeyTarget};
use super::shortcuts::Shortcuts;
use super::*;
use crate::floating::floating_layer::FloatingLayer;

impl EventDispatcher {
    pub(super) fn latched(&mut self, kind: GestureKind) -> &mut Option<EventTarget> {
        match kind {
            GestureKind::Magnify => &mut self.magnify_latched,
            GestureKind::Rotate => &mut self.rotate_latched,
        }
    }

    /// Offers an event to the handlers of a route, the capture phase from the outermost in and
    /// then the bubble phase from the innermost out, until one takes it. `offer` gives it to
    /// one handler.
    pub(super) fn offer_along(
        &mut self,
        route: &[EventTarget],
        mut offer: impl FnMut(&mut Self, &EventTarget) -> EventResult,
    ) -> bool {
        let mut redraw = false;

        for phase in [EventPhase::Capture, EventPhase::Bubble] {
            let order: Vec<&EventTarget> = match phase {
                EventPhase::Capture => route.iter().collect(),
                EventPhase::Bubble => route.iter().rev().collect(),
            };

            for target in order.into_iter().filter(|target| target.phase() == phase) {
                let result = offer(self, target);
                let result = self.drawn(target, result);

                redraw |= result.redraw;

                if result.consumed {
                    self.consumed = true;

                    return redraw;
                }
            }
        }

        redraw
    }

    /// Offers a key to one handler on its way.
    fn offer_key(&mut self, event: &KeyEvent, handler: &KeyTarget) -> bool {
        let result = handler.target.key(event);

        if result.redraw {
            handler.tree.invalidate_paint(handler.target.id());
        }

        if result.consumed {
            self.consumed = true;

            if handler.place == KeyPlace::Around {
                self.key_taken = KeyTaken::ByApp;
            }
        }

        result.redraw
    }

    /// Offers a key to those that hear it before the views, from the outside in.
    fn capture_key(&mut self, event: &KeyEvent, route: &[KeyTarget]) -> bool {
        let mut redraw = false;

        for handler in route.iter().rev() {
            let hears = handler.target.phase() == EventPhase::Capture && handler.place.has_keys();

            if hears && !self.consumed {
                redraw |= self.offer_key(event, handler);
            }
        }

        redraw
    }

    /// Offers a key to those that are in `place`, from the inside out, each with the shortcuts that are for it.
    fn bubble_key(
        &mut self,
        event: &KeyEvent,
        place: KeyPlace,
        shortcuts: &mut Option<Shortcuts>,
        route: &[KeyTarget],
    ) -> bool {
        let mut redraw = false;

        for (index, handler) in route.iter().enumerate() {
            if handler.place != place {
                continue;
            }

            let hears = handler.target.phase() == EventPhase::Bubble && place.has_keys();

            if hears && !self.consumed {
                redraw |= self.offer_key(event, handler);
            }

            if !self.consumed
                && let Some(shortcuts) = shortcuts
                && let Some(depth) = shortcuts.depth_at(index)
            {
                redraw |= self.own_shortcut_at(shortcuts, depth, route);
            }
        }

        redraw
    }

    pub(super) fn key_now(&mut self, event: &KeyEvent) -> bool {
        if event.kind == KeyKind::Down && event.key == Key::Escape && self.in_app_drag.is_some() {
            self.end_press();
            self.consumed = true;

            return true;
        }

        let menus = FloatingLayer::of_window(&self.tree, self.root)
            .filter(|layer| event.kind == KeyKind::Down && layer.has_menu());
        if let Some(keymap) = &self.keymap {
            keymap.note_key(event);
        }

        let mut route = self.key_route();
        let mut redraw = self.capture_key(event, &route);
        let mut shortcuts = self.shortcuts(event, &route);

        if !self.consumed
            && let Some(begun) = &mut shortcuts
        {
            let (seen, ran) = self.go_on_with_sequence(begun, &route);

            redraw |= seen;

            if ran {
                route = self.key_route();
                shortcuts = self.shortcuts(event, &route);
            }
        }

        if !self.consumed
            && let Some(first) = &mut shortcuts
        {
            redraw |= self.first_shortcuts(first, &route);
        }

        redraw |= self.bubble_key(event, KeyPlace::Window, &mut shortcuts, &route);

        // What the window does with a key itself comes before what the key goes on to.
        if !self.consumed && menus.is_none() {
            redraw |= self.own_key(event);
        }

        for place in [KeyPlace::Content, KeyPlace::Opener, KeyPlace::Behind] {
            redraw |= self.bubble_key(event, place, &mut shortcuts, &route);
        }

        if !self.consumed
            && let Some(shortcuts) = &mut shortcuts
        {
            redraw |= self.own_shortcut_at(shortcuts, 0, &route);
        }

        redraw |= self.bubble_key(event, KeyPlace::Around, &mut shortcuts, &route);

        if let Some(layer) = menus {
            if self.key_taken == KeyTaken::ByApp {
                // The app did something else, and what was chosen from is not what it is about now.
                layer.close_menus_from(0);
            }

            // What nothing took is still the menu's: it is not for what is behind it.
            self.consumed = true;
        }

        if self.consumed {
            return redraw;
        }

        let held = &event.modifiers;
        let plain_tab = event.kind == KeyKind::Down
            && event.key == Key::Tab
            && !(held.control || held.alt || held.super_key);

        if plain_tab {
            return redraw | self.move_focus(!held.shift);
        }

        redraw
    }

    /// Copies and selects the text that is selected in the window, and moves in a menu.
    fn own_key(&mut self, event: &KeyEvent) -> bool {
        if let Some(redraw) = self.selection_key(event) {
            return redraw;
        }

        if !self.menu_navigation || event.kind != KeyKind::Down {
            return false;
        }

        match event.key {
            Key::Down => self.move_focus(true),
            Key::Up => self.move_focus(false),
            Key::Home => self.focus_edge(true),
            Key::End => self.focus_edge(false),
            _ => false,
        }
    }

    /// Copies the selected text for the primary modifier with C, and selects all of it with A,
    /// when no handler in the window took the key. None for any other key, or when the window has no selected
    /// text to do it to.
    pub(super) fn selection_key(&mut self, event: &KeyEvent) -> Option<bool> {
        if event.kind != KeyKind::Down || event.modifiers != primary_modifier() {
            return None;
        }

        let slot = self.focus.selection();

        match event.key {
            Key::Letter('C') => {
                let text = slot.copy_text()?;

                self.copied = Some(text);
                self.consumed = true;

                Some(false)
            }
            Key::Letter('A') => {
                // The key is taken when the window has a selected text, even one with nothing to
                // select.
                slot.selected()?;

                self.consumed = true;

                Some(slot.select_all())
            }
            _ => None,
        }
    }

    /// What Tab goes through, in tree order: all of the window, an active focus trap, or the sheet
    /// that is in front of it with what opened from that.
    fn stops(&self) -> Vec<ElementId> {
        self.focus.active_stops()
    }

    /// Moves focus to the next stop in tree order, or the previous one, from the one that has it or had it last, or to
    /// the first or last when none has. It wraps around at the ends.
    pub(super) fn move_focus(&mut self, forward: bool) -> bool {
        let Some(next) = self.focus.next(&self.stops(), forward) else {
            return false;
        };

        // The dispatcher moved focus on its own.
        self.consumed = true;

        let moved = self.focus.focus(Some(next), true, true);

        // A view that takes focus is brought into sight by what scrolls it.
        self.tree.reveal(next) | moved
    }

    pub(super) fn focus_edge(&mut self, first: bool) -> bool {
        let order = self.stops();
        let edge = if first { order.first() } else { order.last() };

        let Some(edge) = edge.copied() else {
            return false;
        };

        self.consumed = true;

        let moved = self.focus.focus(Some(edge), true, true);

        self.tree.reveal(edge) | moved
    }

    pub(super) fn text_now(&mut self, event: &TextInputEvent) -> bool {
        let route = match self.focus.focused() {
            Some(focused) => self.chain_to(focused),
            None => Vec::new(),
        };

        self.offer_along(&route, |_, target| target.text_input(event))
    }

    pub(super) fn scroll_now(&mut self, mut event: ScrollEvent) -> bool {
        let location = event.location;
        let now = seconds_now();
        let phased = event.phase != GesturePhase::None;

        event.window_location = location;
        self.last_location = location;
        self.pointer_inside = true;

        // Fingers touching down start a gesture of their own, and so does a wheel that paused.
        let new_gesture = if phased {
            event.phase == GesturePhase::Began && !event.momentum
        } else {
            self.wheel_phased || now - self.last_wheel > WHEEL_PAUSE
        };

        if new_gesture {
            self.wheel_latched = None;
        }

        self.wheel_phased = phased;
        self.last_wheel = now;
        self.last_wheel_location = location;

        // Latched: to that view and the ones around it, wherever the pointer is. Otherwise to
        // what is under the pointer, and the view that takes it is latched.
        let path = match &self.wheel_latched {
            Some(latched) => self.chain_to(latched.id()),
            None => self.scroll_path_at(location),
        };

        let redraw = self.offer_along(&path, |this, target| {
            let local = this.local_scroll(&event, target);
            let result = target.scroll(&local, this.frame_of(target));

            if result.consumed && this.wheel_latched.is_none() {
                this.wheel_latched = Some(target.clone());
            }

            result
        });

        if redraw && self.in_app_drag.is_some() {
            self.retarget_in_app_drag(location);
        }

        redraw
    }

    /// The scroll as the view sees it, where it was laid out.
    pub(super) fn local_scroll(&self, event: &ScrollEvent, target: &EventTarget) -> ScrollEvent {
        let shift = self.tree.drawn_shift(target.id());

        ScrollEvent {
            location: Point::new(event.location.x - shift.x, event.location.y - shift.y),
            ..*event
        }
    }

    pub(super) fn magnify_now(&mut self, mut event: MagnifyEvent) -> bool {
        self.magnify_scale = match event.phase {
            GesturePhase::Began => event.delta,
            _ => self.magnify_scale * event.delta,
        };
        event.scale = self.magnify_scale;

        self.last_location = event.location;

        self.follow(
            GestureKind::Magnify,
            event.location,
            event.phase,
            |target| target.magnify(&event),
        )
    }

    pub(super) fn rotate_now(&mut self, mut event: RotateEvent) -> bool {
        self.rotate_degrees = match event.phase {
            GesturePhase::Began => event.delta,
            _ => self.rotate_degrees + event.delta,
        };
        event.degrees = self.rotate_degrees;

        self.last_location = event.location;

        self.follow(GestureKind::Rotate, event.location, event.phase, |target| {
            target.rotate(&event)
        })
    }

    /// The beginning of a pinch or twist goes to the innermost view under the pointer that takes
    /// it, and the rest to that one.
    pub(super) fn follow(
        &mut self,
        kind: GestureKind,
        location: Point,
        phase: GesturePhase,
        deliver: impl Fn(&EventTarget) -> EventResult,
    ) -> bool {
        let mut redraw = false;

        if matches!(phase, GesturePhase::Began | GesturePhase::None) {
            *self.latched(kind) = None;

            for target in self.scroll_path_at(location).into_iter().rev() {
                let result = self.drawn(&target, deliver(&target));

                redraw |= result.redraw;

                if result.consumed {
                    self.consumed = true;
                    *self.latched(kind) = Some(target);

                    break;
                }
            }
        } else if let Some(latched) = self.latched(kind).clone() {
            let latched = self.fresh(&latched);

            let result = self.drawn(&latched, deliver(&latched));

            redraw = result.redraw;
            self.consumed |= result.consumed;
        }

        if matches!(phase, GesturePhase::Ended | GesturePhase::Cancelled) {
            *self.latched(kind) = None;
        }

        redraw
    }

    pub(super) fn double_tap_now(&mut self, location: Point) -> bool {
        let mut redraw = false;

        for target in self.scroll_path_at(location).into_iter().rev() {
            let result = self.drawn(&target, target.two_finger_double_tap(location));

            redraw |= result.redraw;

            if result.consumed {
                self.consumed = true;

                break;
            }
        }

        redraw
    }
}

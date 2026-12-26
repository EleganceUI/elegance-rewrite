//! A press, the handlers that watch it, and how it ends.

use super::*;

impl EventDispatcher {
    pub(super) fn moved(
        &mut self,
        location: Point,
        modifiers: Modifiers,
        source: PointerSource,
    ) -> bool {
        // Moving the mouse ends a wheel gesture, but not right after the wheel, when a hand on the
        // wheel moves it a little.
        let from = self.last_wheel_location;
        let apart = (location.x - from.x).hypot(location.y - from.y);

        if self.wheel_latched.is_some()
            && !self.wheel_phased
            && seconds_now() - self.last_wheel > WHEEL_MOVE_GRACE
            && apart > WHEEL_MOVE_SLOP
        {
            self.wheel_latched = None;
        }

        self.last_location = location;

        let path = self.path_at(location);
        let in_press = self.in_press();
        let mut redraw = if source == PointerSource::Touch {
            self.pointer_inside = false;

            if self.hovers.is_empty() {
                false
            } else {
                self.update_hover(&[], in_press)
            }
        } else {
            self.pointer_inside = true;
            self.update_hover(&path, in_press)
        };

        if self.press_dead {
            // A press a handler threw in: the rest of it goes to no handler.
            return redraw;
        }

        redraw |= self.expire_watchers();

        let mut moved = PointerEvent::new(PointerKind::Move, location);

        moved.modifiers = modifiers;
        moved.source = source;

        match self.captured.clone() {
            Some(captor) => {
                let result = self.deliver(&moved, &self.fresh(&captor));

                redraw |= result.redraw;
                self.consumed |= result.consumed;

                if self.in_app_drag.is_some() {
                    redraw |= self.move_in_app_drag(location);
                }

                // If a cancellable captor locks onto the drag (e.g. slider or TextArea scroll),
                // drop non-high-priority watchers so an outer ScrollView cannot steal mid-drag.
                if result.consumed
                    && !result.cancellable
                    && std::mem::replace(&mut self.captured_cancellable, false)
                {
                    self.pending_touch_down = None;

                    let captor_id = captor.id();

                    self.watchers.retain(|watcher| {
                        let keep = watcher.id() == captor_id
                            || watcher
                                .with_recognizer(|r| r.options().priority == GesturePriority::High)
                                .unwrap_or(false);

                        if !keep {
                            reset(watcher);
                        }

                        keep
                    });
                }
            }
            None if source != PointerSource::Touch => {
                let mut hover = PointerEvent::new(PointerKind::Hover, location);

                hover.modifiers = modifiers;
                hover.source = source;

                redraw |= self.bubble(&path, &hover);
            }
            None => {}
        }

        redraw | self.watch(&moved)
    }

    pub(super) fn cancel(
        &mut self,
        location: Point,
        button: PointerButton,
        source: PointerSource,
    ) -> bool {
        self.last_location = location;

        let matches_captured =
            self.captured_button == Some(button) || self.captured_button.is_none();
        let matches_gesture = self.gesture_button == Some(button) || self.gesture_button.is_none();

        if matches_captured || matches_gesture {
            self.pending_touch_down = None;
            self.press_dead = false;
        }

        let mut cancel = PointerEvent::new(PointerKind::Cancel, location);

        cancel.button = button;
        cancel.source = source;

        let mut redraw = false;

        if matches_captured {
            self.captured_button = None;
            self.captured_cancellable = false;

            if let Some(captor) = self.captured.take() {
                let result = self.deliver(&cancel, &self.fresh(&captor));

                redraw |= result.redraw;
                self.consumed |= result.consumed;
            }
        }

        if matches_captured
            || self
                .in_app_drag
                .as_ref()
                .is_some_and(|drag| drag.button == button)
        {
            redraw |= self.cancel_in_app_drag();
        }

        if matches_gesture {
            self.gesture_button = None;

            for watcher in std::mem::take(&mut self.watchers) {
                reset(&watcher);
            }

            for companion in std::mem::take(&mut self.companions) {
                redraw |= self.end_companion(&companion);
            }
        }

        redraw
    }

    pub(super) fn button(&mut self, event: PointerEvent) -> bool {
        self.last_location = event.location;

        let is_touch = event.source == PointerSource::Touch;

        if event.kind == PointerKind::Down {
            self.press_dead = false;
            self.pending_touch_down = is_touch.then_some(event.location);
        }

        let hits = self.tree.hit_test(self.root, event.location);
        let path = self.targets(&hits);
        let mut redraw = if is_touch {
            self.pointer_inside = false;

            if self.hovers.is_empty() {
                false
            } else {
                self.update_hover(&[], true)
            }
        } else {
            self.pointer_inside = true;
            self.update_hover(&path, true)
        };

        // A press that a handler threw in: the rest of it goes to no handler.
        if event.kind == PointerKind::Up && std::mem::take(&mut self.press_dead) {
            self.pending_touch_down = None;

            return redraw;
        }

        if event.kind == PointerKind::Up {
            let matches_gesture = self.gesture_button == Some(event.button);

            if matches_gesture {
                // A long press that came due before the release takes it.
                redraw |= self.expire_watchers();
            }

            // A touch tap that was not stolen by a scroll or gesture commits focus on release,
            // provided the finger stayed on the pressed target (or within tap slop on background).
            if is_touch && let Some(down) = self.pending_touch_down.take() {
                let still_on_target = match &self.captured {
                    Some(captor) => path.iter().any(|target| target.id() == captor.id()),
                    None => (event.location.x - down.x).hypot(event.location.y - down.y) < 8.0,
                };

                if still_on_target {
                    redraw |= self.clear_selection_outside(&path);
                    redraw |= self.focus_press(&path, hits.last().copied());
                }
            }

            let finishing_drag = self
                .in_app_drag
                .as_ref()
                .is_some_and(|drag| drag.button == event.button);

            if self.captured.is_some() && self.captured_button == Some(event.button) {
                redraw |= self.release(&path, &event);
            } else if !finishing_drag {
                redraw |= self.bubble(&path, &event);
            }

            if finishing_drag {
                redraw |= self.finish_in_app_drag(event.location);
            }

            if matches_gesture {
                redraw |= self.watch(&event);
                self.watchers.clear();
                self.gesture_button = None;
            }

            return redraw;
        }

        // A handler of hover that panicked has ended the press this one began.
        if self.press_dead {
            return redraw;
        }

        if !is_touch {
            redraw |= self.clear_selection_outside(&path);
            redraw |= self.focus_press(&path, hits.last().copied());
        }

        redraw |= self.bubble(&path, &event);

        if event.kind == PointerKind::Down
            && (self.gesture_button.is_none()
                || self.gesture_button == Some(event.button)
                || self.captured_button == Some(event.button))
        {
            redraw |= self.attach_gestures(&path, &event);
        }

        redraw
    }

    /// Offers the event to the handlers of the path: first those of the capture phase from the
    /// outermost in, then those of the bubble phase from the innermost out. The first to take it
    /// ends it, and a press that is taken is captured by that handler.
    pub(super) fn bubble(&mut self, path: &[EventTarget], event: &PointerEvent) -> bool {
        let mut redraw = false;

        for phase in [EventPhase::Capture, EventPhase::Bubble] {
            let order: Vec<&EventTarget> = match phase {
                EventPhase::Capture => path.iter().collect(),
                EventPhase::Bubble => path.iter().rev().collect(),
            };

            for target in order {
                if target.phase() != phase {
                    continue;
                }

                let result = self.deliver(event, target);

                redraw |= result.redraw;

                if !result.consumed {
                    continue;
                }

                self.consumed = true;

                if event.kind == PointerKind::Down {
                    // A press taken while another view holds the pointer: that one hears that
                    // its press is over first.
                    let previous = self.captured.take().filter(|p| p.id() != target.id());

                    if let Some(previous) = previous {
                        let cancel = PointerEvent::new(PointerKind::Cancel, event.location);

                        redraw |= self.deliver(&cancel, &previous).redraw;

                        if self
                            .in_app_drag
                            .as_ref()
                            .is_some_and(|drag| drag.source == previous.id())
                        {
                            redraw |= self.cancel_in_app_drag();
                        }
                    }

                    self.captured = Some(target.clone());
                    self.captured_button = Some(event.button);
                    self.captured_cancellable = result.cancellable;
                }

                return redraw;
            }
        }

        redraw
    }

    /// A press anywhere but in the window's selected text, with any button, ends its selection
    /// before the press is dispatched.
    pub(super) fn clear_selection_outside(&mut self, path: &[EventTarget]) -> bool {
        let slot = self.focus.selection();

        match slot.selected() {
            Some(selected) if path.iter().any(|target| target.id() == selected) => false,
            _ => slot.clear(),
        }
    }

    /// The gestures under a press watch it: those inside the handler that took it, and those
    /// around it if it lets them. Gestures of high priority go first, and may take the press from
    /// any handler; those that go along with the press only watch.
    pub(super) fn attach_gestures(&mut self, path: &[EventTarget], event: &PointerEvent) -> bool {
        for watcher in std::mem::take(&mut self.watchers) {
            reset(&watcher);
        }

        for companion in std::mem::take(&mut self.companions) {
            self.end_companion(&companion);
        }

        let captor = self.captured.as_ref().map(EventTarget::id);
        let mut high = Vec::new();
        // Innermost first: the views inside the captor come before it.
        let mut inside_captor = true;

        for target in path.iter().rev() {
            if Some(target.id()) == captor {
                inside_captor = false;
            }

            let Some(options) = target.with_recognizer(|recognizer| recognizer.options()) else {
                continue;
            };

            if options.simultaneous {
                self.companions.push(Companion {
                    target: target.clone(),
                    active: false,
                });
            } else if options.priority == GesturePriority::High {
                high.push(target.clone());
            } else if inside_captor || self.captured_cancellable {
                self.watchers.push(target.clone());
            }
        }

        high.append(&mut self.watchers);
        self.watchers = high;
        self.gesture_button = Some(event.button);

        let redraw = self.watch(event);

        if self.watchers.is_empty() && self.companions.is_empty() {
            self.gesture_button = None;
        }

        redraw
    }

    /// Shows the event of a press to the gestures that watch it. The first to recognize it takes
    /// it over, and those that go along with it see it too.
    pub(super) fn watch(&mut self, event: &PointerEvent) -> bool {
        let mut redraw = false;

        for index in 0..self.companions.len() {
            let target = self.fresh(&self.companions[index].target);

            if self.companions[index].active {
                redraw |= self.deliver(event, &target).redraw;
            } else if self.observe(&target, event) {
                self.companions[index].active = true;
                redraw = true;
            }
        }

        if matches!(event.kind, PointerKind::Up | PointerKind::Cancel) {
            // The press is over; those that were still watching it reset with it.
            self.companions.clear();
        }

        for watcher in self.watchers.clone() {
            let target = self.fresh(&watcher);

            if self.observe(&target, event) {
                return self.take_press(&target);
            }
        }

        redraw
    }

    pub(super) fn observe(&self, target: &EventTarget, event: &PointerEvent) -> bool {
        let local = self.local(event, target);
        let frame = self.frame_of(target);

        target
            .with_recognizer(|recognizer| recognizer.observe(&local, frame))
            .unwrap_or(false)
    }

    /// Lets the gestures whose time came take the press they were waiting for.
    pub(super) fn expire_watchers(&mut self) -> bool {
        let now = seconds_now();
        let mut redraw = false;
        let due = |target: &EventTarget| {
            target
                .with_recognizer(|recognizer| recognizer.deadline())
                .flatten()
                .is_some_and(|deadline| deadline <= now)
        };

        for index in 0..self.companions.len() {
            let target = self.fresh(&self.companions[index].target);

            if !self.companions[index].active
                && due(&target)
                && target
                    .with_recognizer(|recognizer| recognizer.expire())
                    .unwrap_or(false)
            {
                self.companions[index].active = true;
                redraw = true;
            }
        }

        for watcher in self.watchers.clone() {
            let target = self.fresh(&watcher);

            if due(&target)
                && target
                    .with_recognizer(|recognizer| recognizer.expire())
                    .unwrap_or(false)
            {
                return self.take_press(&target);
            }
        }

        redraw
    }

    /// The gesture takes the press: whoever had it hears it ended, and the others that watched
    /// it start over.
    pub(super) fn take_press(&mut self, winner: &EventTarget) -> bool {
        self.pending_touch_down = None;

        let previous = self
            .captured
            .replace(winner.clone())
            .filter(|previous| previous.id() != winner.id());

        if let Some(previous) = previous {
            self.deliver(&self.cancel_event(), &self.fresh(&previous));

            if self
                .in_app_drag
                .as_ref()
                .is_some_and(|drag| drag.source == previous.id())
            {
                self.cancel_in_app_drag();
            }
        }

        for watcher in std::mem::take(&mut self.watchers) {
            if watcher.id() != winner.id() {
                reset(&watcher);
            }
        }

        self.captured_button = self.gesture_button;
        self.captured_cancellable = false;

        if let Some(start) = winner.take_drag_start() {
            self.begin_in_app_drag(winner.id(), start);
        }

        true
    }

    pub(super) fn take_gone_watchers(&mut self) -> Vec<EventTarget> {
        let (gone, kept) = std::mem::take(&mut self.watchers)
            .into_iter()
            .partition(|watcher| !self.tree.contains(watcher.id()));

        self.watchers = kept;

        gone
    }

    pub(super) fn take_gone_companions(&mut self) -> Vec<Companion> {
        let (gone, kept) = std::mem::take(&mut self.companions)
            .into_iter()
            .partition(|companion| !self.tree.contains(companion.target.id()));

        self.companions = kept;

        gone
    }

    /// A gesture that went along with a press stops: one that was recognizing hears it was
    /// cancelled, one that was still watching starts over.
    pub(super) fn end_companion(&self, companion: &Companion) -> bool {
        if companion.active {
            self.deliver(&self.cancel_event(), &companion.target).redraw
        } else {
            reset(&companion.target);

            false
        }
    }

    /// The release goes to the captor, wherever the pointer is, or else along the path.
    pub(super) fn release(&mut self, path: &[EventTarget], event: &PointerEvent) -> bool {
        self.captured_cancellable = false;
        self.captured_button = None;

        match self.captured.take() {
            Some(captor) => {
                let result = self.deliver(event, &self.fresh(&captor));

                self.consumed |= result.consumed;

                result.redraw
            }
            None => self.bubble(path, event),
        }
    }

    /// Pressing focuses the innermost view under the pointer that can take it, without the ring,
    /// or, where there is none, takes focus away. Inside a view that is not focusable or that keeps focus, it stays.
    /// `pressed` is the innermost view there, which need not hear of events.
    pub(super) fn focus_press(&mut self, path: &[EventTarget], pressed: Option<ElementId>) -> bool {
        if path.iter().any(|target| {
            matches!(
                target.focus_role(),
                FocusRole::Blocks | FocusRole::KeepsOnPress
            )
        }) {
            return false;
        }

        let target = path
            .iter()
            .rev()
            .find(|target| is_stop(&self.tree, target.id(), target))
            .map(EventTarget::id);
        let changed = self.focus.focus(target, false, false);

        if let (None, Some(pressed)) = (target, pressed) {
            self.focus.pressed_beside(pressed);
        }

        changed
    }

    pub(super) fn release_disabled_now(&mut self) -> bool {
        let mut redraw = false;

        // The target is looked at as it is now, and a disabled one hears that its press is over.
        if let Some(captor) = self.captured.clone()
            && !self.fresh(&captor).enabled()
        {
            self.captured = None;
            self.captured_button = None;
            self.captured_cancellable = false;
            self.pending_touch_down = None;

            redraw |= self
                .deliver(&self.cancel_event(), &self.fresh(&captor))
                .redraw;
        }

        let (disabled, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.watchers)
            .into_iter()
            .partition(|watcher| !self.fresh(watcher).enabled());

        self.watchers = kept;

        for watcher in disabled {
            reset(&self.fresh(&watcher));
        }

        let (disabled, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.companions)
            .into_iter()
            .partition(|companion| !self.fresh(&companion.target).enabled());

        self.companions = kept;

        for companion in disabled {
            let target = self.fresh(&companion.target);

            redraw |= self.end_companion(&Companion {
                target,
                active: companion.active,
            });
        }

        for kind in [GestureKind::Magnify, GestureKind::Rotate] {
            let disabled = self
                .latched(kind)
                .clone()
                .filter(|latched| !self.fresh(latched).enabled());

            if let Some(latched) = disabled {
                *self.latched(kind) = None;

                redraw |= match kind {
                    GestureKind::Magnify => self.cancel_magnify(&latched),
                    GestureKind::Rotate => self.cancel_rotate(&latched),
                };
            }
        }

        if let Some((id, _)) = &self.dropping.target
            && (!self.tree.contains(*id)
                || self
                    .tree
                    .event_target(*id)
                    .and_then(|target| target.drop_binding())
                    .is_none())
            && let Some((_, binding)) = self.dropping.target.take()
        {
            self.tell_targeted(Some(&binding), false);
            redraw = true;
        }

        redraw |= self.validate_in_app_drag_alive(true);

        // Focus leaves a view that cannot have it any more.
        if let Some(focused) = self.focus.focused()
            && !can_have_focus(&self.tree, focused)
        {
            redraw |= self.focus.focus(None, false, false);
        }

        redraw
    }

    /// Lets go of what has gone from the tree, with the end that the handlers that are still
    /// there can be told of.
    pub(super) fn end_gone(&mut self) -> bool {
        let mut redraw = false;

        if let Some(captor) = self
            .captured
            .take_if(|captor| !self.tree.contains(captor.id()))
        {
            self.captured_button = None;
            self.captured_cancellable = false;
            self.pending_touch_down = None;
            redraw |= self.deliver(&self.cancel_event(), &captor).redraw;
        }

        for watcher in self.take_gone_watchers() {
            reset(&watcher);
        }

        for companion in self.take_gone_companions() {
            redraw |= self.end_companion(&companion);
        }

        let hovers = std::mem::take(&mut self.hovers);

        for hover in hovers {
            if self.tree.contains(hover.target.id()) {
                self.hovers.push(hover);
            } else if hover.reported {
                redraw |= hover.target.hover(false).redraw;
            }
        }

        if let Some((id, _)) = &self.dropping.target
            && !self.tree.contains(*id)
            && let Some((_, binding)) = self.dropping.target.take()
        {
            self.tell_targeted(Some(&binding), false);
            redraw = true;
        }

        redraw |= self.validate_in_app_drag_alive(false);

        let gone = |held: &Option<EventTarget>, tree: &TreeRef| {
            held.as_ref().is_some_and(|held| !tree.contains(held.id()))
        };

        if gone(&self.wheel_latched, &self.tree) {
            self.wheel_latched = None;
        }

        if gone(&self.magnify_latched, &self.tree)
            && let Some(latched) = self.magnify_latched.take()
        {
            redraw |= self.cancel_magnify(&latched);
        }

        if gone(&self.rotate_latched, &self.tree)
            && let Some(latched) = self.rotate_latched.take()
        {
            redraw |= self.cancel_rotate(&latched);
        }

        self.focus.release_gone();

        redraw
    }

    /// Tells the handler, as it is, that its pinch was cancelled.
    pub(super) fn cancel_magnify(&self, target: &EventTarget) -> bool {
        let event = MagnifyEvent {
            location: self.last_location,
            scale: self.magnify_scale,
            delta: 1.0,
            phase: GesturePhase::Cancelled,
        };
        let result = target.with_real(|handler| handler.magnify(&event));

        self.drawn(target, result).redraw
    }

    pub(super) fn cancel_rotate(&self, target: &EventTarget) -> bool {
        let event = RotateEvent {
            location: self.last_location,
            degrees: self.rotate_degrees,
            delta: 0.0,
            phase: GesturePhase::Cancelled,
        };
        let result = target.with_real(|handler| handler.rotate(&event));

        self.drawn(target, result).redraw
    }

    pub(super) fn in_press(&self) -> bool {
        self.captured.is_some()
            || !self.watchers.is_empty()
            || !self.companions.is_empty()
            || self.in_app_drag.is_some()
    }

    /// The rest of the press goes to no handler: its captor hears that it ended.
    pub(super) fn end_press(&mut self) {
        self.press_dead = true;
        self.pending_touch_down = None;
        self.captured_button = None;
        self.captured_cancellable = false;
        self.gesture_button = None;

        if let Some(captor) = self.captured.take() {
            let cancel = self.cancel_event();

            run_app_code(AppCode::EventHandler, || {
                self.deliver(&cancel, &captor);
            });
        }

        self.cancel_in_app_drag();

        for watcher in std::mem::take(&mut self.watchers) {
            run_app_code(AppCode::EventHandler, || reset(&watcher));
        }

        for companion in std::mem::take(&mut self.companions) {
            run_app_code(AppCode::EventHandler, || {
                self.end_companion(&companion);
            });
        }
    }

    pub(super) fn cancel_event(&self) -> PointerEvent {
        PointerEvent::new(PointerKind::Cancel, self.last_location)
    }
}

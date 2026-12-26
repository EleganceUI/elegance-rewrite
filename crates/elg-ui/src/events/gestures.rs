//! Gestures that views recognize: dragging, holding, and what the trackpad does with two fingers.

use crate::events::callback;
use crate::events::event_element::handler_ref;
use crate::events::target::HandlerRef;
use crate::events::{
    EventHandler, EventResult, GestureOptions, GestureRecognizer, MagnifyEvent, PointerEvent,
    PointerKind, RotateEvent,
};
use elg_core::seconds_now;
use elg_geometry::{Point, Rect};
use elg_platform::{GesturePhase, Modifiers, PointerButton};
use std::collections::VecDeque;
use std::rc::Rc;

/// Minimum distance in points along a widget's drag axis before a touch drag locks and claims the
/// gesture from enclosing scroll views.
pub(crate) const TOUCH_DRAG_SLOP: f32 = 6.0;

/// Primary motion axis for touch-vs-scroll disambiguation and directional drag gestures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragAxis {
    Horizontal,
    Vertical,
}

impl From<elg_geometry::Axis> for DragAxis {
    fn from(axis: elg_geometry::Axis) -> Self {
        match axis {
            elg_geometry::Axis::Horizontal => Self::Horizontal,
            elg_geometry::Axis::Vertical => Self::Vertical,
        }
    }
}

/// Outcome of feeding a touch move to [`AxisDragTracker::check_move`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum AxisDragUpdate<T> {
    /// No touch press is pending disambiguation.
    Idle,
    /// Motion has not yet locked along the drag axis; keep returning cancellable.
    Pending,
    /// Motion crossed [`TOUCH_DRAG_SLOP`] along the drag axis; carries `(start_window, payload)`.
    Locked(Point, T),
}

/// Defers locking a touch drag until finger movement crosses [`TOUCH_DRAG_SLOP`] primarily along
/// the widget's drag axis, letting perpendicular touch scrolling win over inner controls.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AxisDragTracker<T: Copy = ()> {
    pending: Option<(Point, T)>,
}

impl<T: Copy> Default for AxisDragTracker<T> {
    fn default() -> Self {
        Self { pending: None }
    }
}

impl<T: Copy> AxisDragTracker<T> {
    pub(crate) fn begin(&mut self, start_window: Point, payload: T) {
        self.pending = Some((start_window, payload));
    }

    pub(crate) fn cancel(&mut self) {
        self.pending = None;
    }

    pub(crate) fn take_pending(&mut self) -> Option<(Point, T)> {
        self.pending.take()
    }

    pub(crate) fn check_move(
        &mut self,
        window_location: Point,
        axis: DragAxis,
    ) -> AxisDragUpdate<T> {
        self.check_move_if(window_location, axis, |_, _| true)
    }

    /// Like [`check_move`](Self::check_move), but also requires `accept(dx, dy)` to return `true`
    /// before locking (used when an inner scroll view yields at its edge to an enclosing scroll).
    pub(crate) fn check_move_if(
        &mut self,
        window_location: Point,
        axis: DragAxis,
        accept: impl FnOnce(f32, f32) -> bool,
    ) -> AxisDragUpdate<T> {
        let Some((start, payload)) = self.pending else {
            return AxisDragUpdate::Idle;
        };

        let dx = window_location.x - start.x;
        let dy = window_location.y - start.y;
        let (along, cross) = match axis {
            DragAxis::Horizontal => (dx, dy),
            DragAxis::Vertical => (dy, dx),
        };

        if along.abs() >= TOUCH_DRAG_SLOP && along.abs() >= cross.abs() && accept(dx, dy) {
            self.pending = None;

            AxisDragUpdate::Locked(start, payload)
        } else {
            AxisDragUpdate::Pending
        }
    }
}

/// A drag that is going on. Locations are in the view's own coordinates, and the translation is
/// measured in the window, so a view that moves with the drag does not feed back into it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragEvent {
    /// Where the pointer is.
    pub location: Point,
    /// Where the press went down.
    pub start_location: Point,
    /// How far the pointer moved since the press.
    pub translation: Point,
    /// Points a second, over the last moments of the drag.
    pub velocity: Point,
    pub button: PointerButton,
    /// Held when the press went down.
    pub modifiers: Modifiers,
}

/// When a drag begins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragOptions {
    /// How far the pointer moves, in points, before the drag begins; 0 begins it on the press.
    pub minimum_distance: f32,
    /// The button that drags.
    pub button: PointerButton,
    /// Hold, then drag: how long the press must be held, in seconds, within `hold_tolerance`
    /// points, before the drag can begin. It then begins at once, where the pointer is, and
    /// follows it. A press that moves sooner is left to the rest. 0 is no hold.
    pub hold: f64,
    pub hold_tolerance: f32,
    /// When set, the drag only recognizes if initial movement past `minimum_distance` is primarily
    /// along this axis. Movement starting along the orthogonal axis fails the drag cleanly so an
    /// enclosing scroll view or orthogonal gesture can take over.
    pub axis: Option<DragAxis>,
}

impl Default for DragOptions {
    fn default() -> Self {
        Self {
            minimum_distance: 4.0,
            button: PointerButton::Left,
            hold: 0.0,
            hold_tolerance: 10.0,
            axis: None,
        }
    }
}

/// How long a long press is held, and what may happen meanwhile.
#[derive(Clone)]
pub struct LongPressOptions {
    /// Seconds held.
    pub duration: f64,
    /// How far the pointer may wander, in points, before the press stops counting.
    pub maximum_distance: f32,
    pub button: PointerButton,
    /// Told true when a press that could become the long press goes down, and false when it
    /// lifts, moves away or is taken by something else: for a highlight while it is held.
    pub pressing: Option<Rc<dyn Fn(bool)>>,
}

impl Default for LongPressOptions {
    fn default() -> Self {
        Self {
            duration: 0.5,
            maximum_distance: 10.0,
            button: PointerButton::Left,
            pressing: None,
        }
    }
}

/// What a view recognizes in the way its events come.
pub trait Gesture: 'static {
    /// The handler that recognizes it, for one mount of a view.
    fn handler(&self, options: GestureOptions) -> HandlerRef;
}

type Action<E> = Option<Rc<dyn Fn(&E)>>;

/// Dragging with the pointer.
#[derive(Clone, Default)]
pub struct DragGesture {
    options: DragOptions,
    began: Action<DragEvent>,
    changed: Action<DragEvent>,
    ended: Action<DragEvent>,
    cancelled: Option<Rc<dyn Fn()>>,
}

#[crate::dot_helpers]
impl DragGesture {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_options(options: DragOptions) -> Self {
        Self {
            options,
            ..Self::default()
        }
    }

    /// Requires movement to begin primarily along `axis`; orthogonal movement yields cleanly.
    pub fn axis(mut self, axis: impl Into<DragAxis>) -> Self {
        self.options.axis = Some(axis.into());

        self
    }

    /// How far the pointer must move, in points, before the drag begins.
    pub fn minimum_distance(mut self, distance: f32) -> Self {
        self.options.minimum_distance = if distance.is_finite() {
            distance.max(0.0)
        } else {
            0.0
        };

        self
    }

    /// Runs when the drag begins.
    pub fn on_began(mut self, action: impl FnMut(&DragEvent) + 'static) -> Self {
        self.began = Some(callback::action_with(action));

        self
    }

    /// Runs when the drag begins and each time the pointer moves during it.
    pub fn on_changed(mut self, action: impl FnMut(&DragEvent) + 'static) -> Self {
        self.changed = Some(callback::action_with(action));

        self
    }

    pub fn on_ended(mut self, action: impl FnMut(&DragEvent) + 'static) -> Self {
        self.ended = Some(callback::action_with(action));

        self
    }

    /// Runs when the drag is given up: a view that went, was disabled, or lost the press to
    /// something else.
    pub fn on_cancelled(mut self, action: impl FnMut() + 'static) -> Self {
        self.cancelled = Some(callback::action(action));

        self
    }
}

impl Gesture for DragGesture {
    fn handler(&self, options: GestureOptions) -> HandlerRef {
        handler_ref(DragRecognizer {
            gesture: self.clone(),
            gesture_options: options,
            tracking: false,
            active: false,
            last: PointerEvent::new(PointerKind::Move, Point::default()),
            last_frame: Rect::default(),
            held_due: 0.0,
            start: Point::default(),
            start_window: Point::default(),
            modifiers: Modifiers::default(),
            samples: VecDeque::new(),
        })
    }
}

/// Holding a press still.
#[derive(Clone)]
pub struct LongPressGesture {
    action: Rc<dyn Fn()>,
    options: LongPressOptions,
}

impl LongPressGesture {
    /// Runs `action` when the press has been held for half a second.
    pub fn new(action: impl FnMut() + 'static) -> Self {
        Self::with_options(action, LongPressOptions::default())
    }

    pub fn with_options(action: impl FnMut() + 'static, options: LongPressOptions) -> Self {
        Self {
            action: callback::action(action),
            options,
        }
    }
}

impl Gesture for LongPressGesture {
    fn handler(&self, gesture_options: GestureOptions) -> HandlerRef {
        handler_ref(LongPressRecognizer {
            gesture: self.clone(),
            gesture_options,
            start: Point::default(),
            due: 0.0,
            pressing: false,
            active: false,
        })
    }
}

/// A pinch or twist, which comes in phases.
pub struct PhasedGesture<E> {
    began: Action<E>,
    changed: Action<E>,
    ended: Action<E>,
    cancelled: Option<Rc<dyn Fn()>>,
}

impl<E> Clone for PhasedGesture<E> {
    fn clone(&self) -> Self {
        Self {
            began: self.began.clone(),
            changed: self.changed.clone(),
            ended: self.ended.clone(),
            cancelled: self.cancelled.clone(),
        }
    }
}

impl<E> Default for PhasedGesture<E> {
    fn default() -> Self {
        Self {
            began: None,
            changed: None,
            ended: None,
            cancelled: None,
        }
    }
}

#[crate::dot_helpers]
impl<E: 'static> PhasedGesture<E> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_began(mut self, action: impl FnMut(&E) + 'static) -> Self {
        self.began = Some(callback::action_with(action));

        self
    }

    pub fn on_changed(mut self, action: impl FnMut(&E) + 'static) -> Self {
        self.changed = Some(callback::action_with(action));

        self
    }

    pub fn on_ended(mut self, action: impl FnMut(&E) + 'static) -> Self {
        self.ended = Some(callback::action_with(action));

        self
    }

    pub fn on_cancelled(mut self, action: impl FnMut() + 'static) -> Self {
        self.cancelled = Some(callback::action(action));

        self
    }

    /// Calls what the phase of the event asks for. It always takes the event.
    fn deliver(&self, event: &E, phase: GesturePhase) -> EventResult {
        let call = |action: &Action<E>| {
            if let Some(action) = action {
                action(event);
            }
        };

        match phase {
            GesturePhase::Began => call(&self.began),
            GesturePhase::None | GesturePhase::Changed => call(&self.changed),
            GesturePhase::Ended => call(&self.ended),
            GesturePhase::Cancelled => {
                if let Some(cancelled) = &self.cancelled {
                    cancelled();
                }
            }
        }

        EventResult {
            consumed: true,
            redraw: true,
            cancellable: false,
        }
    }
}

pub type MagnifyGesture = PhasedGesture<MagnifyEvent>;
pub type RotateGesture = PhasedGesture<RotateEvent>;

struct MagnifyHandler(MagnifyGesture);

impl EventHandler for MagnifyHandler {
    fn magnify(&mut self, event: &MagnifyEvent) -> EventResult {
        self.0.deliver(event, event.phase)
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

        self.0 = other.0.clone();

        true
    }
}

struct RotateHandler(RotateGesture);

impl EventHandler for RotateHandler {
    fn rotate(&mut self, event: &RotateEvent) -> EventResult {
        self.0.deliver(event, event.phase)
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

        self.0 = other.0.clone();

        true
    }
}

impl Gesture for MagnifyGesture {
    fn handler(&self, _: GestureOptions) -> HandlerRef {
        handler_ref(MagnifyHandler(self.clone()))
    }
}

impl Gesture for RotateGesture {
    fn handler(&self, _: GestureOptions) -> HandlerRef {
        handler_ref(RotateHandler(self.clone()))
    }
}

/// Two fingers tapping twice, which usually zooms to fit.
#[derive(Clone)]
pub struct TwoFingerDoubleTapGesture {
    action: Rc<dyn Fn(Point)>,
}

impl TwoFingerDoubleTapGesture {
    pub fn new(action: impl FnMut(Point) + 'static) -> Self {
        Self {
            action: callback::action_of(action),
        }
    }
}

struct TwoFingerDoubleTapHandler(TwoFingerDoubleTapGesture);

impl EventHandler for TwoFingerDoubleTapHandler {
    fn two_finger_double_tap(&mut self, location: Point) -> EventResult {
        (self.0.action)(location);

        EventResult {
            consumed: true,
            redraw: true,
            cancellable: false,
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

        self.0 = other.0.clone();

        true
    }
}

impl Gesture for TwoFingerDoubleTapGesture {
    fn handler(&self, _: GestureOptions) -> HandlerRef {
        handler_ref(TwoFingerDoubleTapHandler(self.clone()))
    }
}

fn distance(a: Point, b: Point) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

struct Sample {
    time: f64,
    location: Point,
}

struct DragRecognizer {
    gesture: DragGesture,
    gesture_options: GestureOptions,
    /// A press of the button is down.
    tracking: bool,
    /// And it became the drag.
    active: bool,
    /// The last event of the press, and the frame then: a hold begins there.
    last: PointerEvent,
    last_frame: Rect,
    /// When it has been held long enough.
    held_due: f64,
    start: Point,
    start_window: Point,
    modifiers: Modifiers,
    samples: VecDeque<Sample>,
}

/// How far back the speed of a drag looks.
const VELOCITY_WINDOW: f64 = 0.1;

impl DragRecognizer {
    fn options(&self) -> &DragOptions {
        &self.gesture.options
    }

    fn begin(&mut self, event: &PointerEvent, frame: Rect) -> bool {
        self.active = true;

        let drag = self.drag_event(event, frame);

        if let Some(began) = self.gesture.began.clone() {
            began(&drag);
        }

        if let Some(changed) = self.gesture.changed.clone() {
            changed(&drag);
        }

        true
    }

    fn drag_event(&self, event: &PointerEvent, frame: Rect) -> DragEvent {
        DragEvent {
            location: Point::new(event.location.x - frame.x, event.location.y - frame.y),
            start_location: self.start,
            translation: Point::new(
                event.window_location.x - self.start_window.x,
                event.window_location.y - self.start_window.y,
            ),
            velocity: self.velocity(),
            button: self.options().button,
            modifiers: self.modifiers,
        }
    }

    /// Keeps the last moments of the drag, for its velocity.
    fn sample(&mut self, location: Point) {
        let now = seconds_now();

        self.samples.push_back(Sample {
            time: now,
            location,
        });

        while self.samples.len() > 2
            && self
                .samples
                .front()
                .is_some_and(|first| now - first.time > VELOCITY_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    fn velocity(&self) -> Point {
        let (Some(first), Some(last)) = (self.samples.front(), self.samples.back()) else {
            return Point::default();
        };

        let seconds = (last.time - first.time) as f32;

        if self.samples.len() < 2 || seconds <= 0.0 {
            return Point::default();
        }

        Point::new(
            (last.location.x - first.location.x) / seconds,
            (last.location.y - first.location.y) / seconds,
        )
    }
}

impl GestureRecognizer for DragRecognizer {
    fn observe(&mut self, event: &PointerEvent, frame: Rect) -> bool {
        match event.kind {
            PointerKind::Down => {
                if event.button != self.options().button {
                    return false;
                }

                self.tracking = true;
                self.start = Point::new(event.location.x - frame.x, event.location.y - frame.y);
                self.start_window = event.window_location;
                self.modifiers = event.modifiers;
                self.samples.clear();
                self.sample(event.window_location);
                self.last = *event;
                self.last_frame = frame;
                self.held_due = if self.options().hold > 0.0 {
                    seconds_now() + self.options().hold
                } else {
                    0.0
                };

                self.options().hold <= 0.0
                    && self.options().minimum_distance <= 0.0
                    && self.options().axis.is_none()
                    && self.begin(event, frame)
            }
            PointerKind::Move => {
                if !self.tracking {
                    return false;
                }

                self.sample(event.window_location);
                self.last = *event;
                self.last_frame = frame;

                if self.options().hold > 0.0 {
                    // Moved before it was held: this is not the press of this drag.
                    if distance(event.window_location, self.start_window)
                        > self.options().hold_tolerance
                    {
                        self.tracking = false;
                    }

                    return false;
                }

                let dx = event.window_location.x - self.start_window.x;
                let dy = event.window_location.y - self.start_window.y;
                let dist = dx.hypot(dy);
                let threshold = self.options().minimum_distance.max(0.0);

                if let Some(axis) = self.options().axis {
                    let required = if threshold > 0.0 {
                        threshold
                    } else {
                        f32::EPSILON
                    };

                    if dist < required {
                        return false;
                    }

                    let (along, cross) = match axis {
                        DragAxis::Horizontal => (dx.abs(), dy.abs()),
                        DragAxis::Vertical => (dy.abs(), dx.abs()),
                    };

                    // Orthogonal movement: fail cleanly for the rest of this press.
                    if cross > along {
                        self.tracking = false;

                        return false;
                    }

                    return self.begin(event, frame);
                }

                dist >= threshold && self.begin(event, frame)
            }
            PointerKind::Up | PointerKind::Cancel => {
                self.reset();

                false
            }
            PointerKind::Hover => false,
        }
    }

    fn reset(&mut self) {
        self.tracking = false;
        self.active = false;
    }

    /// Hold, then drag: held long enough, it begins where the pointer is.
    fn deadline(&self) -> Option<f64> {
        (self.tracking && !self.active && self.options().hold > 0.0).then_some(self.held_due)
    }

    fn expire(&mut self) -> bool {
        if !self.tracking
            || self.active
            || self.options().hold <= 0.0
            || seconds_now() < self.held_due
        {
            return false;
        }

        // Measured from here, so that what it lifts does not jump.
        let (last, frame) = (self.last, self.last_frame);

        self.start_window = last.window_location;
        self.start = Point::new(last.location.x - frame.x, last.location.y - frame.y);

        self.begin(&last, frame)
    }

    fn options(&self) -> GestureOptions {
        self.gesture_options
    }
}

impl EventHandler for DragRecognizer {
    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        if !self.active {
            return EventResult::NONE;
        }

        match event.kind {
            PointerKind::Move => {
                self.sample(event.window_location);

                if let Some(changed) = self.gesture.changed.clone() {
                    changed(&self.drag_event(event, frame));
                }

                EventResult {
                    consumed: true,
                    redraw: true,
                    cancellable: false,
                }
            }
            PointerKind::Up => {
                if event.button != self.options().button {
                    return EventResult::NONE;
                }

                self.sample(event.window_location);
                self.active = false;
                self.tracking = false;

                if let Some(ended) = self.gesture.ended.clone() {
                    ended(&self.drag_event(event, frame));
                }

                EventResult {
                    consumed: true,
                    redraw: true,
                    cancellable: false,
                }
            }
            PointerKind::Cancel => {
                self.active = false;
                self.tracking = false;

                if let Some(cancelled) = self.gesture.cancelled.clone() {
                    cancelled();
                }

                EventResult {
                    redraw: true,
                    ..EventResult::NONE
                }
            }
            PointerKind::Down | PointerKind::Hover => EventResult::NONE,
        }
    }

    fn recognizer(&mut self) -> Option<&mut dyn GestureRecognizer> {
        Some(self)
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

        self.gesture = other.gesture.clone();
        self.gesture_options = other.gesture_options;

        true
    }
}

struct LongPressRecognizer {
    gesture: LongPressGesture,
    gesture_options: GestureOptions,
    start: Point,
    due: f64,
    pressing: bool,
    active: bool,
}

impl LongPressRecognizer {
    fn set_pressing(&mut self, pressing: bool) {
        if self.pressing == pressing {
            return;
        }

        self.pressing = pressing;

        if let Some(told) = self.gesture.options.pressing.clone() {
            told(pressing);
        }
    }
}

impl GestureRecognizer for LongPressRecognizer {
    fn observe(&mut self, event: &PointerEvent, _: Rect) -> bool {
        match event.kind {
            PointerKind::Down => {
                if event.button != self.gesture.options.button {
                    return false;
                }

                self.start = event.window_location;
                self.due = seconds_now() + self.gesture.options.duration;
                self.set_pressing(true);
            }
            PointerKind::Move => {
                if self.pressing
                    && distance(event.window_location, self.start)
                        > self.gesture.options.maximum_distance
                {
                    self.reset();
                }
            }
            PointerKind::Up | PointerKind::Cancel => self.reset(),
            PointerKind::Hover => {}
        }

        false
    }

    fn deadline(&self) -> Option<f64> {
        (self.pressing && !self.active).then_some(self.due)
    }

    fn expire(&mut self) -> bool {
        if !self.pressing || self.active || seconds_now() < self.due {
            return false;
        }

        self.active = true;

        (self.gesture.action)();

        true
    }

    fn reset(&mut self) {
        self.active = false;
        self.set_pressing(false);
    }

    fn options(&self) -> GestureOptions {
        self.gesture_options
    }
}

impl EventHandler for LongPressRecognizer {
    /// After it fired, the rest of the press is its own.
    fn pointer(&mut self, event: &PointerEvent, _: Rect) -> EventResult {
        if !self.active {
            return EventResult::NONE;
        }

        if matches!(event.kind, PointerKind::Up | PointerKind::Cancel) {
            self.active = false;
            self.set_pressing(false);
        }

        EventResult {
            consumed: event.kind != PointerKind::Cancel,
            redraw: true,
            cancellable: false,
        }
    }

    fn recognizer(&mut self) -> Option<&mut dyn GestureRecognizer> {
        Some(self)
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

        self.gesture = other.gesture.clone();
        self.gesture_options = other.gesture_options;

        true
    }
}

//! In-app drag and drop: draggable sources with typed payloads and optional floating previews,
//! and typed drop destinations that track targeting, validation, and drop delivery.

use crate::controls::control::IntoBinding;
use crate::environment::EnvironmentValues;
use crate::environment::prop::Number;
use crate::events::callback;
use crate::events::event_element::{DisabledKey, handled, handler_ref};
use crate::events::{
    EventHandler, EventResult, GestureOptions, GestureRecognizer, PointerEvent, PointerKind,
};
use crate::view::{IntoView, View};
use elg_core::seconds_now;
use elg_geometry::{Point, Rect};
use elg_platform::{PointerButton, PointerSource};
use elg_reactive::{Binding, untrack};
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::rc::Rc;

/// Default drag slop in points for mouse and pen drags.
const DEFAULT_MINIMUM_DISTANCE: f32 = 4.0;
/// Default touch long-press hold duration in seconds so touch drags do not hijack scrolling.
const DEFAULT_HOLD_DURATION: f64 = 0.35;
/// Maximum pointer movement in points allowed while holding a press before cancelling the hold.
const DEFAULT_HOLD_TOLERANCE: f32 = 8.0;

type PayloadMaker = Rc<dyn Fn() -> Box<dyn Any>>;
type PreviewMaker = Rc<dyn Fn() -> View>;
type TypedValidate<T> = Rc<dyn Fn(&T, Point) -> bool>;
type TypedMove<T> = Rc<dyn Fn(&T, Point)>;
type ErasedValidate = Rc<dyn Fn(&dyn Any, Point) -> bool>;
type ErasedMove = Rc<dyn Fn(&dyn Any, Point)>;
type ErasedDrop = Rc<dyn Fn(Box<dyn Any>, Point) -> bool>;

/// How a press on a draggable view activates an in-app drag session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DragActivation {
    /// Mouse and pen start after moving past `minimum_distance`; touch starts after holding still
    /// for `hold_duration` so touch scrolling in `ScrollView` is not hijacked.
    #[default]
    Automatic,
    /// Any pointer source starts after moving past `minimum_distance`.
    Immediate,
    /// Any pointer source starts after holding still for `hold_duration`.
    LongPress,
}

/// How an in-app drag session finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragOutcome {
    /// A drop destination accepted the payload.
    Dropped,
    /// The pointer was released with no accepting destination under it.
    Missed,
    /// The drag was cancelled by Escape, pointer cancellation, or source removal/disabling.
    Cancelled,
}

impl DragOutcome {
    /// Whether a drop destination accepted the payload.
    pub fn was_dropped(self) -> bool {
        self == Self::Dropped
    }
}

/// Configuration for a draggable view.
#[derive(Clone)]
pub struct DraggableOptions {
    pub button: PointerButton,
    pub activation: DragActivation,
    /// Distance in points the pointer must move before starting a slop-activated drag.
    pub minimum_distance: f32,
    /// Seconds the press must be held still before starting a hold-activated drag.
    pub hold_duration: f64,
    /// Maximum drift in points allowed during a hold before giving up on starting a drag.
    pub hold_tolerance: f32,
    /// Offset of the drag preview from the pointer in window points.
    pub preview_offset: Point,
    preview: Option<PreviewMaker>,
    dragging: Option<Binding<bool>>,
    on_begin: Option<Rc<dyn Fn()>>,
    on_end: Option<Rc<dyn Fn(DragOutcome)>>,
}

impl Default for DraggableOptions {
    fn default() -> Self {
        Self {
            button: PointerButton::Left,
            activation: DragActivation::Automatic,
            minimum_distance: DEFAULT_MINIMUM_DISTANCE,
            hold_duration: DEFAULT_HOLD_DURATION,
            hold_tolerance: DEFAULT_HOLD_TOLERANCE,
            preview_offset: Point::default(),
            preview: None,
            dragging: None,
            on_begin: None,
            on_end: None,
        }
    }
}

#[crate::dot_helpers]
impl DraggableOptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// The pointer button that starts a drag. Defaults to `PointerButton::Left`.
    pub fn button(mut self, button: impl Into<PointerButton>) -> Self {
        self.button = button.into();

        self
    }

    /// How a press activates a drag on mouse, pen, and touch. Defaults to `DragActivation::Automatic`.
    pub fn activation(mut self, activation: impl Into<DragActivation>) -> Self {
        self.activation = activation.into();

        self
    }

    /// Distance in points the pointer must travel before a slop-activated drag begins.
    pub fn minimum_distance(mut self, distance: impl Number) -> Self {
        self.minimum_distance = distance.to_f32().max(0.0);

        self
    }

    /// Seconds the press must be held still before a hold-activated drag begins.
    pub fn hold_duration(mut self, seconds: f64) -> Self {
        self.hold_duration = seconds.max(0.0);

        self
    }

    /// Maximum distance in points the pointer may wander while holding before cancelling the hold.
    pub fn hold_tolerance(mut self, distance: impl Number) -> Self {
        self.hold_tolerance = distance.to_f32().max(0.0);

        self
    }

    /// Custom preview view rendered in the window's floating layer at the pointer while dragging.
    pub fn preview<V: IntoView>(mut self, preview: impl Fn() -> V + 'static) -> Self {
        self.preview = Some(Rc::new(move || preview().into_view()));

        self
    }

    /// Offset in window points applied to the drag preview relative to the pointer.
    pub fn preview_offset(mut self, offset: impl Into<Point>) -> Self {
        self.preview_offset = offset.into();

        self
    }

    /// Reactive binding set to `true` while this view is actively being dragged and `false` when it ends.
    pub fn dragging(mut self, dragging: impl IntoBinding<bool>) -> Self {
        self.dragging = Some(dragging.into_binding());

        self
    }

    /// Runs when the drag session starts.
    pub fn on_begin(mut self, action: impl FnMut() + 'static) -> Self {
        self.on_begin = Some(callback::action(action));

        self
    }

    /// Runs when the drag session ends with its [`DragOutcome`].
    pub fn on_end(mut self, action: impl FnMut(DragOutcome) + 'static) -> Self {
        self.on_end = Some(callback::action_of(action));

        self
    }
}

/// Configuration for a typed drop destination accepting payloads of type `T`.
pub struct DropDestinationOptions<T: 'static> {
    is_targeted: Option<Binding<bool>>,
    on_targeted: Option<Rc<dyn Fn(bool)>>,
    on_move: Option<TypedMove<T>>,
    validate: Option<TypedValidate<T>>,
}

impl<T: 'static> Clone for DropDestinationOptions<T> {
    fn clone(&self) -> Self {
        Self {
            is_targeted: self.is_targeted,
            on_targeted: self.on_targeted.clone(),
            on_move: self.on_move.clone(),
            validate: self.validate.clone(),
        }
    }
}

impl<T: 'static> Default for DropDestinationOptions<T> {
    fn default() -> Self {
        Self {
            is_targeted: None,
            on_targeted: None,
            on_move: None,
            validate: None,
        }
    }
}

#[crate::dot_helpers]
impl<T: 'static> DropDestinationOptions<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reactive binding set to `true` while a valid drag is targeting this destination and `false` otherwise.
    pub fn is_targeted(mut self, targeted: impl IntoBinding<bool>) -> Self {
        self.is_targeted = Some(targeted.into_binding());

        self
    }

    /// Called with `true` when this view becomes the active drop target and `false` when it stops.
    pub fn on_targeted(mut self, action: impl FnMut(bool) + 'static) -> Self {
        self.on_targeted = Some(callback::action_of(action));

        self
    }

    /// Called with the dragged payload and local pointer location as the pointer moves over this target.
    pub fn on_move(mut self, action: impl FnMut(&T, Point) + 'static) -> Self {
        let action = RefCell::new(action);

        self.on_move = Some(Rc::new(move |payload, at| {
            if let Ok(mut action) = action.try_borrow_mut() {
                action(payload, at);
            }
        }));

        self
    }

    /// Predicate tested with the payload and local pointer location before targeting or dropping.
    /// Returning `false` skips this destination so enclosing destinations may accept the drag.
    pub fn validate(mut self, predicate: impl FnMut(&T, Point) -> bool + 'static) -> Self {
        let predicate = RefCell::new(predicate);

        self.validate = Some(Rc::new(move |payload, at| {
            predicate
                .try_borrow_mut()
                .is_ok_and(|mut predicate| predicate(payload, at))
        }));

        self
    }
}

/// Live draggable state shared between the handler and an active drag session so parent
/// `View::update` calls keep `dragging` bindings, `preview_offset`, and `on_end` fresh.
pub(crate) struct DraggableRuntime {
    pub(crate) preview_offset: Point,
    pub(crate) dragging: Option<Binding<bool>>,
    pub(crate) on_end: Option<Rc<dyn Fn(DragOutcome)>>,
    pub(crate) active: bool,
}

/// Everything the dispatcher needs when a draggable source activates.
pub struct DragStart {
    pub(crate) payload_type: TypeId,
    pub(crate) make_payload: PayloadMaker,
    pub(crate) button: PointerButton,
    pub(crate) location: Point,
    pub(crate) preview: Option<PreviewMaker>,
    pub(crate) on_begin: Option<Rc<dyn Fn()>>,
    pub(crate) environment: EnvironmentValues,
    pub(crate) runtime: Rc<RefCell<DraggableRuntime>>,
}

/// Live targeting callbacks shared between [`DropDestinationHandler`] and an active drag session
/// so in-place `View::update` keeps `is_targeted` bindings and `on_targeted` callbacks fresh even
/// if the destination is later disabled or unmounted before untargeting.
pub(crate) struct TargetNotify {
    pub(crate) is_targeted: Option<Binding<bool>>,
    pub(crate) on_targeted: Option<Rc<dyn Fn(bool)>>,
    pub(crate) targeted: bool,
}

/// What a drop destination exposes to the dispatcher while enabled.
#[derive(Clone)]
pub struct DropDestinationBinding {
    pub(crate) payload_type: TypeId,
    pub(crate) validate: Option<ErasedValidate>,
    pub(crate) on_move: Option<ErasedMove>,
    pub(crate) on_drop: ErasedDrop,
    pub(crate) notify: Rc<RefCell<TargetNotify>>,
}

impl DropDestinationBinding {
    pub(crate) fn set_targeted(&self, targeted: bool) {
        let (binding, action) = {
            let mut notify = self.notify.borrow_mut();

            notify.targeted = targeted;

            (notify.is_targeted, notify.on_targeted.clone())
        };

        if let Some(binding) = binding {
            binding.set(targeted);
        }

        if let Some(action) = action {
            action(targeted);
        }
    }
}

/// Migrates a reactive `bool` binding during in-place update when the state is currently `true`
/// without toggling if both bindings already point to the same underlying `State<bool>`.
fn migrate_active_binding(old: Option<Binding<bool>>, new: Option<Binding<bool>>) {
    match (old, new) {
        (Some(old), Some(new)) => {
            if !untrack(|| new.get()) {
                old.set(false);
                new.set(true);
            }
        }
        (Some(old), None) => old.set(false),
        (None, Some(new)) => new.set(true),
        (None, None) => {}
    }
}

fn distance(a: Point, b: Point) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

struct DraggableHandler {
    payload_type: TypeId,
    make_payload: PayloadMaker,
    options: DraggableOptions,
    environment: EnvironmentValues,
    runtime: Rc<RefCell<DraggableRuntime>>,
    tracking: bool,
    active: bool,
    source: PointerSource,
    start_window: Point,
    last_location: Point,
    held_due: f64,
    pending_start: Option<DragStart>,
}

impl DraggableHandler {
    fn uses_hold(&self, source: PointerSource) -> bool {
        match self.options.activation {
            DragActivation::Automatic => source == PointerSource::Touch,
            DragActivation::Immediate => false,
            DragActivation::LongPress => true,
        }
    }

    fn activate(&mut self, location: Point) -> bool {
        self.active = true;
        self.tracking = false;
        self.runtime.borrow_mut().active = true;
        self.pending_start = Some(DragStart {
            payload_type: self.payload_type,
            make_payload: self.make_payload.clone(),
            button: self.options.button,
            location,
            preview: self.options.preview.clone(),
            on_begin: self.options.on_begin.clone(),
            environment: self.environment.clone(),
            runtime: self.runtime.clone(),
        });

        true
    }
}

impl GestureRecognizer for DraggableHandler {
    fn observe(&mut self, event: &PointerEvent, _frame: Rect) -> bool {
        match event.kind {
            PointerKind::Down => {
                if event.button != self.options.button {
                    return false;
                }

                self.tracking = true;
                self.source = event.source;
                self.start_window = event.window_location;
                self.last_location = event.window_location;

                if self.uses_hold(event.source) {
                    if self.options.hold_duration <= 0.0 {
                        self.held_due = 0.0;

                        return self.activate(event.window_location);
                    }

                    self.held_due = seconds_now() + self.options.hold_duration;

                    false
                } else {
                    self.held_due = 0.0;

                    self.options.minimum_distance <= 0.0 && self.activate(event.window_location)
                }
            }
            PointerKind::Move => {
                if !self.tracking {
                    return false;
                }

                self.last_location = event.window_location;

                if self.uses_hold(self.source) {
                    if distance(event.window_location, self.start_window)
                        > self.options.hold_tolerance
                    {
                        self.tracking = false;
                    }

                    return false;
                }

                distance(event.window_location, self.start_window) >= self.options.minimum_distance
                    && self.activate(event.window_location)
            }
            PointerKind::Up | PointerKind::Cancel => {
                self.reset();

                false
            }
            PointerKind::Hover => false,
        }
    }

    fn deadline(&self) -> Option<f64> {
        (self.tracking
            && !self.active
            && self.uses_hold(self.source)
            && self.options.hold_duration > 0.0)
            .then_some(self.held_due)
    }

    fn expire(&mut self) -> bool {
        if !self.tracking
            || self.active
            || !self.uses_hold(self.source)
            || seconds_now() < self.held_due
        {
            return false;
        }

        self.activate(self.last_location)
    }

    fn reset(&mut self) {
        self.tracking = false;
        self.active = false;
        self.pending_start = None;
    }

    fn options(&self) -> GestureOptions {
        GestureOptions::default()
    }
}

impl EventHandler for DraggableHandler {
    fn pointer(&mut self, event: &PointerEvent, _frame: Rect) -> EventResult {
        if !self.active {
            return EventResult::NONE;
        }

        match event.kind {
            PointerKind::Move => EventResult {
                consumed: true,
                redraw: true,
                cancellable: false,
            },
            PointerKind::Up => {
                if event.button != self.options.button {
                    return EventResult::NONE;
                }

                self.active = false;
                self.tracking = false;
                self.pending_start = None;

                EventResult {
                    consumed: true,
                    redraw: true,
                    cancellable: false,
                }
            }
            PointerKind::Cancel => {
                self.active = false;
                self.tracking = false;
                self.pending_start = None;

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

    fn take_drag_start(&mut self) -> Option<DragStart> {
        self.pending_start.take()
    }

    fn as_any_handler(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        let old_dragging = self.options.dragging;
        let new_dragging = other.options.dragging;

        self.payload_type = other.payload_type;
        self.make_payload = other.make_payload.clone();
        self.options = other.options.clone();
        self.environment = other.environment.clone();

        let is_active = {
            let mut runtime = self.runtime.borrow_mut();

            runtime.preview_offset = self.options.preview_offset;
            runtime.dragging = new_dragging;
            runtime.on_end = self.options.on_end.clone();

            runtime.active
        };

        if is_active {
            migrate_active_binding(old_dragging, new_dragging);
        }

        true
    }
}

struct DropDestinationHandler {
    payload_type: TypeId,
    validate: Option<ErasedValidate>,
    on_move: Option<ErasedMove>,
    on_drop: ErasedDrop,
    notify: Rc<RefCell<TargetNotify>>,
    environment: EnvironmentValues,
}

impl EventHandler for DropDestinationHandler {
    fn drop_destination_binding(&self) -> Option<DropDestinationBinding> {
        if untrack(|| self.environment.get::<DisabledKey>()) {
            return None;
        }

        Some(DropDestinationBinding {
            payload_type: self.payload_type,
            validate: self.validate.clone(),
            on_move: self.on_move.clone(),
            on_drop: self.on_drop.clone(),
            notify: self.notify.clone(),
        })
    }

    fn as_any_handler(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        let (new_targeted, new_on_targeted) = {
            let other_notify = other.notify.borrow();

            (other_notify.is_targeted, other_notify.on_targeted.clone())
        };
        let (old_targeted, was_targeted) = {
            let mut notify = self.notify.borrow_mut();
            let old = notify.is_targeted;

            notify.is_targeted = new_targeted;
            notify.on_targeted = new_on_targeted;

            (old, notify.targeted)
        };

        self.payload_type = other.payload_type;
        self.validate = other.validate.clone();
        self.on_move = other.on_move.clone();
        self.on_drop = other.on_drop.clone();
        self.environment = other.environment.clone();

        if was_targeted {
            migrate_active_binding(old_targeted, new_targeted);
        }

        true
    }
}

/// Modifiers that make a view an in-app drag source.
#[crate::dot_helpers]
pub trait DraggableExt: IntoView + Sized {
    /// Makes the view draggable with a cloneable `payload` value.
    fn draggable<T: Clone + 'static>(self, payload: T) -> View {
        self.draggable_with(payload, |options| options)
    }

    /// Makes the view draggable with `payload` and the options that `options` sets on the defaults:
    /// `.draggable(item_id, preview: || ..., dragging: is_dragging)` in `elg!`.
    fn draggable_with<T: Clone + 'static>(
        self,
        payload: T,
        options: impl FnOnce(DraggableOptions) -> DraggableOptions,
    ) -> View {
        self.draggable_from_with(move || payload.clone(), options)
    }

    /// Makes the view draggable with a payload produced lazily when the drag starts.
    fn draggable_from<T: 'static>(self, payload: impl Fn() -> T + 'static) -> View {
        self.draggable_from_with(payload, |options| options)
    }

    /// Makes the view draggable with a lazy payload and the options that `options` sets on the
    /// defaults.
    fn draggable_from_with<T: 'static>(
        self,
        payload: impl Fn() -> T + 'static,
        options: impl FnOnce(DraggableOptions) -> DraggableOptions,
    ) -> View {
        let options = options(DraggableOptions::default());
        let make_payload: PayloadMaker = Rc::new(move || Box::new(payload()));
        let payload_type = TypeId::of::<T>();

        handled(self, move |context| {
            let runtime = Rc::new(RefCell::new(DraggableRuntime {
                preview_offset: options.preview_offset,
                dragging: options.dragging,
                on_end: options.on_end.clone(),
                active: false,
            }));

            handler_ref(DraggableHandler {
                payload_type,
                make_payload: make_payload.clone(),
                options: options.clone(),
                environment: context.environment().clone(),
                runtime,
                tracking: false,
                active: false,
                source: PointerSource::Mouse,
                start_window: Point::default(),
                last_location: Point::default(),
                held_due: 0.0,
                pending_start: None,
            })
        })
    }
}

impl<V: IntoView> DraggableExt for V {}

/// Modifiers that make a view an in-app drop destination.
#[crate::dot_helpers]
pub trait DropDestinationExt: IntoView + Sized {
    /// Accepts in-app drags carrying a payload of type `T`. `on_drop` receives the payload and
    /// the local drop location in this view's drawn frame, returning whether the drop was accepted.
    fn drop_destination<T: 'static>(self, on_drop: impl FnMut(T, Point) -> bool + 'static) -> View {
        self.drop_destination_with(on_drop, |options| options)
    }

    /// Accepts in-app drags carrying a payload of type `T`, with the options that `options` sets
    /// on the defaults: `.drop_destination(|id: usize, at| ..., is_targeted: hovered)` in `elg!`.
    fn drop_destination_with<T: 'static>(
        self,
        on_drop: impl FnMut(T, Point) -> bool + 'static,
        options: impl FnOnce(DropDestinationOptions<T>) -> DropDestinationOptions<T>,
    ) -> View {
        let options = options(DropDestinationOptions::default());
        let payload_type = TypeId::of::<T>();
        let on_drop = RefCell::new(on_drop);
        let erased_drop: ErasedDrop = Rc::new(move |payload, at| {
            let Ok(value) = payload.downcast::<T>() else {
                return false;
            };

            on_drop
                .try_borrow_mut()
                .is_ok_and(|mut action| action(*value, at))
        });
        let erased_validate: Option<ErasedValidate> = options.validate.map(|validate| {
            let erased: ErasedValidate = Rc::new(move |payload, at| {
                payload
                    .downcast_ref::<T>()
                    .is_some_and(|value| validate(value, at))
            });

            erased
        });
        let erased_move: Option<ErasedMove> = options.on_move.map(|on_move| {
            let erased: ErasedMove = Rc::new(move |payload, at| {
                if let Some(value) = payload.downcast_ref::<T>() {
                    on_move(value, at);
                }
            });

            erased
        });
        let is_targeted = options.is_targeted;
        let on_targeted = options.on_targeted;

        handled(self, move |context| {
            handler_ref(DropDestinationHandler {
                payload_type,
                validate: erased_validate.clone(),
                on_move: erased_move.clone(),
                on_drop: erased_drop.clone(),
                notify: Rc::new(RefCell::new(TargetNotify {
                    is_targeted,
                    on_targeted: on_targeted.clone(),
                    targeted: false,
                })),
                environment: context.environment().clone(),
            })
        })
    }
}

impl<V: IntoView> DropDestinationExt for V {}

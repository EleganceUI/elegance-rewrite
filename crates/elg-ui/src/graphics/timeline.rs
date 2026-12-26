//! Declarative frame-clock and multi-phase animation views: [`TimelineView`], [`PhaseAnimator`],
//! [`ValueKeyframeAnimator`], and [`ReducedMotionKey`].

use crate::environment::prop::{IntoProp, Number, Prop};
use crate::environment::{EnvironmentKey, EnvironmentScope, EnvironmentValues};
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::transition::AnimationValue;
use crate::view::update::{update_only_child, watch_owned_children};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::{
    Animation, Interpolate, KeyframePlayback, MIN_TIMELINE_INTERVAL, PhaseClock, PhaseStep,
    ReducedMotionPolicy, TimelineCadence, TimelineClock, TimelineSample, TimelineSchedule,
    TimelineWake, ValueTimeline, frame_time, with_animation,
};
use elg_core::{AppCode, run_app_code};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_reactive::{KeptStates, Scope, Signal, State, effect, on_scope_end, untrack};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Small tolerance in seconds for floating-point interval comparisons (1 nanosecond).
const TIME_EPSILON: f64 = 1e-9;

/// Whether the user or environment prefers reduced motion.
///
/// [`TimelineView`], [`PhaseAnimator`], and [`ValueKeyframeAnimator`] read this key and apply
/// their configured [`ReducedMotionPolicy`]. By default, continuous per-frame animation schedules
/// pause under reduced motion while periodic schedules such as clocks keep ticking.
pub struct ReducedMotionKey;

impl EnvironmentKey for ReducedMotionKey {
    type Value = bool;

    const NAME: &'static str = "elg.reduced_motion";

    fn default_value(_: &EnvironmentValues) -> bool {
        false
    }
}

/// Reactive frame-clock context passed to a [`TimelineView`] content closure.
///
/// `TimelineContext` is `Copy` and owned by the mounted [`TimelineView`]'s scope. Reading any
/// accessor inside a reactive prop closure (`move || ...`), `Computed`, or `effect` subscribes
/// only that property without rebuilding views. Reading directly inside the `TimelineView` builder
/// closure updates the child view in place on each scheduled tick.
#[derive(Clone, Copy)]
pub struct TimelineContext {
    sample: State<TimelineSample>,
}

impl TimelineContext {
    /// Current frame clock timestamp in seconds (tracked read).
    pub fn time(self) -> f64 {
        self.sample.get().time
    }

    /// Current frame clock timestamp in seconds without tracking.
    pub fn peek_time(self) -> f64 {
        self.sample.peek().time
    }

    /// Active elapsed seconds since mount, excluding paused and hidden time (tracked read).
    pub fn elapsed(self) -> f64 {
        self.sample.get().elapsed
    }

    /// Active elapsed seconds since mount without tracking.
    pub fn peek_elapsed(self) -> f64 {
        self.sample.peek().elapsed
    }

    /// Seconds elapsed since the previous scheduled tick, or `0.0` on mount/resume (tracked read).
    pub fn delta(self) -> f64 {
        self.sample.get().delta
    }

    /// Monotonic tick counter, starting at `0` on mount (tracked read).
    pub fn tick(self) -> u64 {
        self.sample.get().tick
    }

    /// Current effective cadence (`Live`, `Periodic`, or `Paused`) (tracked read).
    pub fn cadence(self) -> TimelineCadence {
        self.sample.get().cadence
    }

    /// Whether the timeline is currently paused (tracked read).
    pub fn is_paused(self) -> bool {
        self.sample.get().cadence == TimelineCadence::Paused
    }

    /// Full [`TimelineSample`] snapshot (tracked read).
    pub fn sample(self) -> TimelineSample {
        self.sample.get()
    }

    /// A reactive [`Signal<f64>`] reading [`time`](Self::time).
    pub fn time_signal(self) -> Signal<f64> {
        Signal::new(move || self.time())
    }

    /// A reactive [`Signal<f64>`] reading [`elapsed`](Self::elapsed).
    pub fn elapsed_signal(self) -> Signal<f64> {
        Signal::new(move || self.elapsed())
    }
}

/// Hosts a reactive content builder under `parent`: runs the builder once when it only captures
/// signals into child props (zero view rebuilds), or reconciles the child in place via
/// `update_only_child` when the builder reads reactive state directly.
fn mount_reactive_content(
    context: &LowerContext,
    parent: ElementId,
    make_view: Rc<dyn Fn() -> View>,
) {
    let run_scope: Rc<RefCell<Option<Scope>>> = Rc::default();
    let drop_scope = run_scope.clone();

    // Registered before `watch_owned_children` so child element scopes end before `run_scope`
    // drops on unmount (`Scope` runs cleanups in reverse registration order).
    on_scope_end(move || {
        let scope = drop_scope.borrow_mut().take();
        drop(scope);
    });

    watch_owned_children(context, parent);

    let kept = KeptStates::new();
    let last_view = RefCell::new(View::empty());
    let mounted = Cell::new(false);
    let ctx = context.clone();

    effect(move || {
        let next_scope = Scope::new();
        let mut built = None;

        // Tracked: reactive reads directly inside `make_view` subscribe this effect.
        {
            let _env = EnvironmentScope::enter(ctx.environment());

            next_scope.run(|| {
                run_app_code(AppCode::Body, || {
                    built = Some(kept.run(|| make_view()));
                });
            });
        }

        let Some(new_view) = built else {
            return;
        };

        untrack(|| {
            if !ctx.tree().contains(parent) {
                return;
            }

            if !mounted.replace(true) {
                let child = new_view.lower_owned(&ctx);

                ctx.tree().attach(parent, child);
                *last_view.borrow_mut() = new_view;
                *run_scope.borrow_mut() = Some(next_scope);
            } else {
                let old_view = last_view.replace(new_view.clone());

                update_only_child(&new_view, &old_view, parent, &ctx);

                // Drop the previous run's scope only after children have been rebound to the new run.
                let previous = run_scope.borrow_mut().replace(next_scope);
                drop(previous);
            }
        });
    });
}

/// Shared trigger configuration for [`PhaseAnimator`] and [`ValueKeyframeAnimator`].
#[derive(Clone)]
pub(crate) enum PhaseTriggerMode {
    AutoPlay,
    OnChange(Rc<dyn Fn() -> Box<dyn FnMut() -> bool>>),
    WhileActive(Prop<bool>),
}

/// Transparent wrapper element shared by [`TimelineView`], [`PhaseAnimator`], and
/// [`ValueKeyframeAnimator`].
struct ScheduledElement {
    name: &'static str,
    wake: Rc<dyn Fn() -> TimelineWake>,
    describe: Rc<dyn Fn(&mut crate::accessibility::inspect::Inspection)>,
}

impl ScheduledElement {
    fn content(layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }
}

impl ElementKind for ScheduledElement {
    fn name(&self) -> &'static str {
        self.name
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        (self.describe)(out);
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        Self::content(layout, id).map_or(Size::default(), |content| {
            layout.size_that_fits(content, proposal)
        })
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        if let Some(content) = Self::content(layout, id) {
            layout.place(content, Point::new(bounds.x, bounds.y), proposal);
        }
    }

    fn wrapped_child(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        Self::content(layout, id)
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(content) = Self::content(layout, id) {
            layout.paint(content, list);
        }

        match (self.wake)() {
            TimelineWake::Idle => {}
            TimelineWake::NextFrame => list.animating = true,
            TimelineWake::At(time) => list.wake_at(time),
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        Self::content(layout, id).is_some_and(|content| layout.hit_test(content, point, path))
    }
}

/// A declarative view that drives time-based updates on a [`TimelineSchedule`].
///
/// Use [`TimelineView::animation`] for per-frame continuous animations paced by the window's frame
/// clock, or [`TimelineView::periodic`] for fixed-interval updates (such as 1-second clocks) that
/// sleep between ticks without waking at display refresh rate. Stops requesting frames immediately
/// when paused, hidden, or unmounted.
pub struct TimelineView {
    schedule: TimelineSchedule,
    paused: Prop<bool>,
    content: Rc<dyn Fn(TimelineContext) -> View>,
}

#[crate::dot_helpers]
impl TimelineView {
    /// Creates a `TimelineView` driven by `schedule`.
    pub fn new<V: IntoView>(
        schedule: impl Into<TimelineSchedule>,
        content: impl Fn(TimelineContext) -> V + 'static,
    ) -> Self {
        Self {
            schedule: schedule.into(),
            paused: Prop::Value(false),
            content: Rc::new(move |ctx| content(ctx).into_view()),
        }
    }

    /// Shorthand for a per-frame animation timeline (`TimelineSchedule::animation()`).
    pub fn animation<V: IntoView>(content: impl Fn(TimelineContext) -> V + 'static) -> Self {
        Self::new(TimelineSchedule::animation(), content)
    }

    /// Shorthand for a fixed-interval periodic timeline ticking every `interval` seconds.
    pub fn periodic<V: IntoView>(
        interval: impl Number,
        content: impl Fn(TimelineContext) -> V + 'static,
    ) -> Self {
        Self::new(
            TimelineSchedule::periodic(f64::from(interval.to_f32())),
            content,
        )
    }

    /// Pauses the timeline while `paused` is `true` (zero idle wakeups while paused).
    pub fn paused(mut self, paused: impl IntoProp<bool>) -> Self {
        self.paused = paused.into_prop();

        self
    }

    /// Sets the minimum interval in seconds between updates.
    pub fn minimum_interval(mut self, seconds: impl Number) -> Self {
        self.schedule = self.schedule.minimum_interval(f64::from(seconds.to_f32()));

        self
    }

    /// Sets how this timeline responds when [`ReducedMotionKey`] is enabled.
    pub fn reduced_motion(mut self, policy: impl Into<ReducedMotionPolicy>) -> Self {
        self.schedule = self.schedule.reduced_motion(policy.into());

        self
    }
}

impl IntoView for TimelineView {
    fn into_view(self) -> View {
        View::new(self)
    }
}

struct TimelineShared {
    clock: RefCell<TimelineClock>,
    paused: Cell<bool>,
    reduced_motion: Cell<bool>,
    visible: Cell<bool>,
    sample: State<TimelineSample>,
    content: RefCell<Rc<dyn Fn(TimelineContext) -> View>>,
    content_version: State<u64>,
}

impl TimelineShared {
    fn is_active(&self) -> bool {
        self.visible.get() && !self.paused.get()
    }

    fn advance(&self, now: f64, visible: bool) -> bool {
        self.visible.set(visible);

        let active = self.is_active();
        let reduced = self.reduced_motion.get();
        let updated = {
            let mut clock = self.clock.borrow_mut();

            clock.advance(now, active, reduced).then(|| clock.sample())
        };

        if let Some(sample) = updated {
            self.sample.set(sample);

            return true;
        }

        false
    }

    fn wake(&self) -> TimelineWake {
        self.clock
            .borrow()
            .wake(self.is_active(), self.reduced_motion.get())
    }
}

impl ViewNode for TimelineView {
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let initial_paused = untrack(|| self.paused.get(context.environment()));
        let initial_reduced = untrack(|| context.environment().get::<ReducedMotionKey>());
        let clock = TimelineClock::new(
            self.schedule,
            frame_time(),
            !initial_paused,
            initial_reduced,
        );
        let sample = State::new(clock.sample());
        let shared = Rc::new(TimelineShared {
            clock: RefCell::new(clock),
            paused: Cell::new(initial_paused),
            reduced_motion: Cell::new(initial_reduced),
            visible: Cell::new(true),
            sample,
            content: RefCell::new(self.content.clone()),
            content_version: State::new(0),
        });

        let wake_shared = shared.clone();
        let inspect_shared = shared.clone();
        let id = context.tree().insert(ScheduledElement {
            name: "TimelineView",
            wake: Rc::new(move || wake_shared.wake()),
            describe: Rc::new(move |out| {
                let sample = inspect_shared.sample.peek();

                out.property("cadence", format!("{:?}", sample.cadence));
                out.property("elapsed", format!("{:.2}s", sample.elapsed));
                out.property("tick", sample.tick);

                if matches!(inspect_shared.wake(), TimelineWake::NextFrame) {
                    out.badges.animating = true;
                }
            }),
        });

        context
            .tree()
            .keep_binding(id, "timeline_shared", shared.clone());

        let tick_shared = shared.clone();

        context.tree().register_frame_tick(
            id,
            Rc::new(move |visible| tick_shared.advance(frame_time(), visible)),
        );

        let paused_shared = shared.clone();

        context.bind_as(
            id,
            "paused",
            self.paused.clone(),
            move |_: &mut ScheduledElement, paused| {
                if paused_shared.paused.replace(paused) == paused {
                    return Change::None;
                }

                paused_shared.advance(frame_time(), paused_shared.visible.get());

                Change::Paint
            },
        );

        let reduced_shared = shared.clone();
        let reduced_prop = Prop::from_environment(|env| env.get::<ReducedMotionKey>());

        context.bind_as(
            id,
            "reduced_motion",
            reduced_prop,
            move |_: &mut ScheduledElement, reduced| {
                if reduced_shared.reduced_motion.replace(reduced) == reduced {
                    return Change::None;
                }

                reduced_shared.advance(frame_time(), reduced_shared.visible.get());

                Change::Paint
            },
        );

        let timeline_ctx = TimelineContext { sample };
        let content_shared = shared.clone();

        mount_reactive_content(
            context,
            id,
            Rc::new(move || {
                content_shared.content_version.get();

                let content = content_shared.content.borrow().clone();

                content(timeline_ctx)
            }),
        );

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        if old
            .as_any()
            .and_then(|old| old.downcast_ref::<TimelineView>())
            .is_none()
        {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "timeline_shared")
            .and_then(|entry| entry.downcast::<TimelineShared>().ok())
        else {
            return false;
        };

        let schedule_changed = {
            let mut clock = shared.clock.borrow_mut();

            clock.set_schedule(
                self.schedule,
                frame_time(),
                shared.is_active(),
                shared.reduced_motion.get(),
            )
        };

        if schedule_changed {
            shared.sample.set(shared.clock.borrow().sample());
            context.tree().invalidate_paint(id);
        }

        let same_content = Rc::ptr_eq(&*shared.content.borrow(), &self.content);

        if !same_content {
            *shared.content.borrow_mut() = self.content.clone();
            shared
                .content_version
                .set(shared.content_version.peek() + 1);
        }

        let reduced_prop = Prop::from_environment(|env| env.get::<ReducedMotionKey>());

        context.rebind::<ScheduledElement, bool>(id, "paused", self.paused.clone())
            && context.rebind::<ScheduledElement, bool>(id, "reduced_motion", reduced_prop)
    }
}

/// Declaratively cycles through a sequence of phases, handing a reactive [`Signal<P>`] to its
/// content closure and wrapping each phase transition in [`with_animation`].
///
/// By default, `PhaseAnimator` repeats continuously on mount. Use [`trigger`](Self::trigger) to
/// run once per trigger change, [`active`](Self::active) to cycle only while a condition holds, or
/// [`paused`](Self::paused) to pause in place with zero idle wakeups.
pub struct PhaseAnimator<P: Clone + PartialEq + 'static> {
    phases: Vec<P>,
    content: Rc<dyn Fn(Signal<P>) -> View>,
    animation: Rc<dyn Fn(&P) -> Animation>,
    dwell: Rc<dyn Fn(&P) -> f64>,
    playback: KeyframePlayback,
    explicit_plays: bool,
    mode: PhaseTriggerMode,
    paused: Prop<bool>,
    reduced_motion: ReducedMotionPolicy,
}

#[crate::dot_helpers]
impl<P: Clone + PartialEq + 'static> PhaseAnimator<P> {
    /// Creates a `PhaseAnimator` that cycles continuously through `phases` with a default
    /// `Animation::ease_in_out(0.35)` transition.
    pub fn new<V: IntoView>(
        phases: impl IntoIterator<Item = P>,
        content: impl Fn(Signal<P>) -> V + 'static,
    ) -> Self {
        Self {
            phases: phases.into_iter().collect(),
            content: Rc::new(move |phase| content(phase).into_view()),
            animation: Rc::new(|_| Animation::ease_in_out(0.35)),
            dwell: Rc::new(|_| 0.0),
            playback: KeyframePlayback {
                delay: 0.0,
                plays: -1,
                autoreverses: false,
            },
            explicit_plays: false,
            mode: PhaseTriggerMode::AutoPlay,
            paused: Prop::Value(false),
            reduced_motion: ReducedMotionPolicy::PauseAnimation,
        }
    }

    /// Sets a uniform transition [`Animation`] for every phase change.
    pub fn animation(mut self, animation: impl Into<Animation>) -> Self {
        let animation = animation.into();
        self.animation = Rc::new(move |_| animation.clone());

        self
    }

    /// Sets a per-phase transition [`Animation`] chosen for the phase being entered.
    pub fn animation_for(mut self, animation: impl Fn(&P) -> Animation + 'static) -> Self {
        self.animation = Rc::new(animation);

        self
    }

    /// Sets a uniform hold time in seconds at each phase after its transition finishes.
    pub fn dwell(mut self, seconds: impl Number) -> Self {
        let s = f64::from(seconds.to_f32());
        let dwell = if s.is_finite() { s.max(0.0) } else { 0.0 };
        self.dwell = Rc::new(move |_| dwell);

        self
    }

    /// Sets a per-phase hold time in seconds after entering that phase.
    pub fn dwell_for(mut self, dwell: impl Fn(&P) -> f64 + 'static) -> Self {
        self.dwell = Rc::new(dwell);

        self
    }

    /// Plays forever when `true`, or once when `false`.
    pub fn repeating(mut self, repeating: bool) -> Self {
        self.playback.plays = if repeating { -1 } else { 1 };
        self.explicit_plays = true;

        self
    }

    /// Plays `count` cycles (at least once).
    pub fn repeat_count(mut self, count: i32) -> Self {
        self.playback.plays = count.max(1);
        self.explicit_plays = true;

        self
    }

    /// Reverses back through the phases on every second play when `true`.
    pub fn autoreverses(mut self, autoreverses: bool) -> Self {
        self.playback.autoreverses = autoreverses;

        self
    }

    /// Waits `seconds` before the first transition starts.
    pub fn delay(mut self, seconds: impl Number) -> Self {
        let s = f64::from(seconds.to_f32());
        self.playback.delay = if s.is_finite() { s.max(0.0) } else { 0.0 };

        self
    }

    /// Pauses phase progression while `paused` is `true` (zero idle wakeups while paused).
    pub fn paused(mut self, paused: impl IntoProp<bool>) -> Self {
        self.paused = paused.into_prop();

        self
    }

    /// Runs the phase sequence while `active` is `true` and resets to the first phase when `false`.
    pub fn active(mut self, active: impl IntoProp<bool>) -> Self {
        self.mode = PhaseTriggerMode::WhileActive(active.into_prop());

        self
    }

    /// Stays idle at the first phase until `trigger` changes, then plays through the sequence once
    /// (unless `repeating` or `repeat_count` was explicitly set).
    pub fn trigger(mut self, trigger: impl AnimationValue + Clone) -> Self {
        self.mode = PhaseTriggerMode::OnChange(Rc::new(move || trigger.clone().into_watcher()));

        if !self.explicit_plays {
            self.playback.plays = 1;
        }

        self
    }

    /// Sets how this animator responds when [`ReducedMotionKey`] is enabled.
    pub fn reduced_motion(mut self, policy: impl Into<ReducedMotionPolicy>) -> Self {
        self.reduced_motion = policy.into();

        self
    }
}

impl<P: Clone + PartialEq + 'static> IntoView for PhaseAnimator<P> {
    fn into_view(self) -> View {
        View::new(self)
    }
}

struct PhaseShared<P: Clone + PartialEq + 'static> {
    phases: Vec<P>,
    animation: Rc<dyn Fn(&P) -> Animation>,
    dwell: Rc<dyn Fn(&P) -> f64>,
    clock: RefCell<PhaseClock>,
    paused: Cell<bool>,
    active_gate: Cell<bool>,
    reduced_motion: Cell<bool>,
    visible: Cell<bool>,
    current: State<P>,
}

impl<P: Clone + PartialEq + 'static> PhaseShared<P> {
    fn is_active(&self) -> bool {
        self.visible.get() && !self.paused.get() && self.active_gate.get()
    }

    fn dwell_of(&self, index: usize) -> f64 {
        let value = (self.dwell)(&self.phases[index]);

        if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        }
    }

    fn step_duration(&self, index: usize) -> f64 {
        let anim = (self.animation)(&self.phases[index]).total_duration();
        let anim = if anim.is_finite() { anim.max(0.0) } else { 0.0 };

        anim + self.dwell_of(index)
    }

    fn advance(&self, now: f64, visible: bool) -> bool {
        self.visible.set(visible);

        let active = self.is_active();
        let reduced = self.reduced_motion.get();
        let step = self
            .clock
            .borrow_mut()
            .advance(now, active, reduced, |next_idx| {
                self.step_duration(next_idx)
            });

        let Some(PhaseStep { index, animated }) = step else {
            return false;
        };

        let next_value = self.phases[index].clone();

        if animated {
            let anim = (self.animation)(&next_value);

            with_animation(anim, || self.current.set(next_value));
        } else {
            self.current.set(next_value);
        }

        true
    }

    fn wake(&self) -> TimelineWake {
        self.clock
            .borrow()
            .wake(frame_time(), self.is_active(), self.reduced_motion.get())
    }
}

struct EmptyAnimator;

impl ElementKind for EmptyAnimator {
    fn name(&self) -> &'static str {
        "PhaseAnimator"
    }

    fn flattened_by_layouts(&self) -> bool {
        true
    }
}

impl<P: Clone + PartialEq + 'static> ViewNode for PhaseAnimator<P> {
    fn lower(&self, context: &LowerContext) -> ElementId {
        let Some(first) = self.phases.first().cloned() else {
            return context.tree().insert(EmptyAnimator);
        };

        let initial_paused = untrack(|| self.paused.get(context.environment()));
        let initial_reduced = untrack(|| context.environment().get::<ReducedMotionKey>());
        let initial_active = match &self.mode {
            PhaseTriggerMode::AutoPlay | PhaseTriggerMode::OnChange(_) => true,
            PhaseTriggerMode::WhileActive(prop) => untrack(|| prop.get(context.environment())),
        };
        let auto_start = match &self.mode {
            PhaseTriggerMode::AutoPlay => true,
            PhaseTriggerMode::OnChange(_) => false,
            PhaseTriggerMode::WhileActive(_) => initial_active,
        };
        let initial_dwell = {
            let d = (self.dwell)(&first);
            if d.is_finite() { d.max(0.0) } else { 0.0 }
        };
        let clock = PhaseClock::new(
            self.phases.len(),
            self.playback,
            self.reduced_motion,
            auto_start,
            frame_time(),
            initial_dwell,
        );
        let current = State::new(first);
        let shared = Rc::new(PhaseShared {
            phases: self.phases.clone(),
            animation: self.animation.clone(),
            dwell: self.dwell.clone(),
            clock: RefCell::new(clock),
            paused: Cell::new(initial_paused),
            active_gate: Cell::new(initial_active),
            reduced_motion: Cell::new(initial_reduced),
            visible: Cell::new(true),
            current,
        });

        let wake_shared = shared.clone();
        let inspect_shared = shared.clone();
        let id = context.tree().insert(ScheduledElement {
            name: "PhaseAnimator",
            wake: Rc::new(move || wake_shared.wake()),
            describe: Rc::new(move |out| {
                let clock = inspect_shared.clock.borrow();

                out.property("phase", clock.index());
                out.property("phases", inspect_shared.phases.len());

                if clock.is_running() && inspect_shared.is_active() {
                    out.badges.animating = true;
                }
            }),
        });

        let tick_shared = shared.clone();

        context.tree().register_frame_tick(
            id,
            Rc::new(move |visible| tick_shared.advance(frame_time(), visible)),
        );

        let paused_shared = shared.clone();

        context.bind_as(
            id,
            "paused",
            self.paused.clone(),
            move |_: &mut ScheduledElement, paused| {
                if paused_shared.paused.replace(paused) == paused {
                    return Change::None;
                }

                paused_shared.advance(frame_time(), paused_shared.visible.get());

                Change::Paint
            },
        );

        let reduced_shared = shared.clone();
        let reduced_prop = Prop::from_environment(|env| env.get::<ReducedMotionKey>());

        context.bind_as(
            id,
            "reduced_motion",
            reduced_prop,
            move |_: &mut ScheduledElement, reduced| {
                if reduced_shared.reduced_motion.replace(reduced) == reduced {
                    return Change::None;
                }

                reduced_shared.advance(frame_time(), reduced_shared.visible.get());

                Change::Paint
            },
        );

        match &self.mode {
            PhaseTriggerMode::AutoPlay => {}
            PhaseTriggerMode::OnChange(make_watcher) => {
                let mut watcher = make_watcher();
                let tree = context.tree().downgrade();
                let trigger_shared = shared.clone();

                effect(move || {
                    if watcher()
                        && let Some(tree) = tree.upgrade()
                    {
                        let initial_dwell = trigger_shared.dwell_of(0);

                        trigger_shared
                            .clock
                            .borrow_mut()
                            .trigger(frame_time(), initial_dwell);

                        let first = trigger_shared.phases[0].clone();

                        if trigger_shared.current.peek() != first {
                            trigger_shared.current.set(first);
                        }

                        tree.invalidate_paint(id);
                    }
                });
            }
            PhaseTriggerMode::WhileActive(active_prop) => {
                let initialized = Rc::new(Cell::new(false));
                let active_shared = shared.clone();

                context.bind_as(
                    id,
                    "active",
                    active_prop.clone(),
                    move |_: &mut ScheduledElement, active| {
                        let first_run = !initialized.replace(true);

                        if !first_run && active_shared.active_gate.get() == active {
                            return Change::None;
                        }

                        active_shared.active_gate.set(active);

                        if active {
                            if !first_run {
                                let initial_dwell = active_shared.dwell_of(0);

                                active_shared
                                    .clock
                                    .borrow_mut()
                                    .trigger(frame_time(), initial_dwell);
                            }
                        } else {
                            let reset = active_shared.clock.borrow_mut().reset();

                            if reset {
                                let start = active_shared.phases[0].clone();

                                active_shared.current.set(start);
                            }
                        }

                        Change::Paint
                    },
                );
            }
        }

        let phase_signal = Signal::from(current);
        let content = self.content.clone();

        mount_reactive_content(context, id, Rc::new(move || content(phase_signal)));

        id
    }
}

/// Drives a [`ValueTimeline<T>`] on the frame clock and hands the continuously interpolated value
/// as a reactive [`Signal<T>`] to its content closure.
///
/// Supports any [`Interpolate`] type (`f32`, `f64`, `Point`, `Size`, `Rect`, `Transform2D`,
/// `Color`, `ShapeStyle`), enabling continuous keyframe sequences on arbitrary non-layer
/// properties such as `Progress` sweep, stroke dash phase, colors, gradients, and layout sizes.
pub struct ValueKeyframeAnimator<T: Interpolate + PartialEq + 'static> {
    timeline: ValueTimeline<T>,
    content: Rc<dyn Fn(Signal<T>) -> View>,
    playback: KeyframePlayback,
    mode: PhaseTriggerMode,
    paused: Prop<bool>,
    reduced_motion: ReducedMotionPolicy,
}

#[crate::dot_helpers]
impl<T: Interpolate + PartialEq + 'static> ValueKeyframeAnimator<T> {
    /// Creates an animator that plays `timeline` once on mount (matching `KeyframeAnimator`).
    pub fn new<V: IntoView>(
        timeline: ValueTimeline<T>,
        content: impl Fn(Signal<T>) -> V + 'static,
    ) -> Self {
        Self {
            timeline,
            content: Rc::new(move |value| content(value).into_view()),
            playback: KeyframePlayback::default(),
            mode: PhaseTriggerMode::AutoPlay,
            paused: Prop::Value(false),
            reduced_motion: ReducedMotionPolicy::PauseAnimation,
        }
    }

    /// Plays forever when `true`, or once when `false`.
    pub fn repeating(mut self, repeating: bool) -> Self {
        self.playback.plays = if repeating { -1 } else { 1 };

        self
    }

    /// Plays `count` times (at least once).
    pub fn repeat_count(mut self, count: i32) -> Self {
        self.playback.plays = count.max(1);

        self
    }

    /// Runs backwards on every second play when `true`.
    pub fn autoreverses(mut self, autoreverses: bool) -> Self {
        self.playback.autoreverses = autoreverses;

        self
    }

    /// Waits `seconds` before playback begins.
    pub fn delay(mut self, seconds: impl Number) -> Self {
        let s = f64::from(seconds.to_f32());
        self.playback.delay = if s.is_finite() { s.max(0.0) } else { 0.0 };

        self
    }

    /// Pauses playback while `paused` is `true` (zero idle wakeups while paused).
    pub fn paused(mut self, paused: impl IntoProp<bool>) -> Self {
        self.paused = paused.into_prop();

        self
    }

    /// Plays `timeline` while `active` is `true` and resets to its initial value when `false`.
    pub fn active(mut self, active: impl IntoProp<bool>) -> Self {
        self.mode = PhaseTriggerMode::WhileActive(active.into_prop());

        self
    }

    /// Stays idle at the initial value until `trigger` changes, then replays `timeline`.
    pub fn trigger(mut self, trigger: impl AnimationValue + Clone) -> Self {
        self.mode = PhaseTriggerMode::OnChange(Rc::new(move || trigger.clone().into_watcher()));

        self
    }

    /// Sets how this animator responds when [`ReducedMotionKey`] is enabled.
    pub fn reduced_motion(mut self, policy: impl Into<ReducedMotionPolicy>) -> Self {
        self.reduced_motion = policy.into();

        self
    }
}

impl<T: Interpolate + PartialEq + 'static> IntoView for ValueKeyframeAnimator<T> {
    fn into_view(self) -> View {
        View::new(self)
    }
}

struct ValueKeyframeShared<T: Interpolate + PartialEq + 'static> {
    timeline: ValueTimeline<T>,
    playback: KeyframePlayback,
    reduced_policy: ReducedMotionPolicy,
    running: Cell<bool>,
    elapsed: Cell<f64>,
    last_time: Cell<Option<f64>>,
    next_reduced_due: Cell<Option<f64>>,
    paused: Cell<bool>,
    active_gate: Cell<bool>,
    reduced_motion: Cell<bool>,
    visible: Cell<bool>,
    value: State<T>,
}

impl<T: Interpolate + PartialEq + 'static> ValueKeyframeShared<T> {
    fn reduced_interval(&self) -> Option<f64> {
        if !self.reduced_motion.get() {
            return None;
        }

        match self.reduced_policy {
            ReducedMotionPolicy::Periodic(interval) => {
                let s = if interval.is_finite() && interval > 0.0 {
                    interval.max(MIN_TIMELINE_INTERVAL)
                } else {
                    1.0
                };
                Some(s)
            }
            _ => None,
        }
    }

    fn is_paused_by_reduced_motion(&self) -> bool {
        self.reduced_motion.get()
            && matches!(
                self.reduced_policy,
                ReducedMotionPolicy::PauseAnimation | ReducedMotionPolicy::PauseAll
            )
    }

    fn is_active(&self) -> bool {
        self.running.get()
            && !self.timeline.is_empty()
            && self.visible.get()
            && !self.paused.get()
            && self.active_gate.get()
            && !self.is_paused_by_reduced_motion()
    }

    fn restart(&self, now: f64) {
        self.elapsed.set(0.0);
        self.running.set(!self.timeline.is_empty());
        self.last_time.set(now.is_finite().then_some(now));
        self.next_reduced_due.set(None);

        let (initial, still) = self.timeline.sample_playback(0.0, self.playback);

        self.running.set(still);

        if self.value.peek() != initial {
            self.value.set(initial);
        }
    }

    fn reset(&self) {
        self.elapsed.set(0.0);
        self.running.set(false);
        self.last_time.set(None);
        self.next_reduced_due.set(None);

        let initial = self.timeline.initial().clone();

        if self.value.peek() != initial {
            self.value.set(initial);
        }
    }

    fn advance(&self, now: f64, visible: bool) -> bool {
        self.visible.set(visible);

        if !now.is_finite() || !self.is_active() {
            self.last_time.set(None);
            self.next_reduced_due.set(None);

            return false;
        }

        if let Some(interval) = self.reduced_interval() {
            let Some(prev) = self.last_time.get() else {
                self.last_time.set(Some(now));
                self.next_reduced_due.set(Some(now + interval));

                return false;
            };
            let due = self.next_reduced_due.get().unwrap_or(prev + interval);

            if now + TIME_EPSILON < due {
                self.next_reduced_due.set(Some(due));

                return false;
            }

            let dt = (now - prev).max(0.0);
            let steps = ((now + TIME_EPSILON - due) / interval).floor().max(0.0) + 1.0;

            self.elapsed.set(self.elapsed.get() + dt);
            self.last_time.set(Some(now));
            self.next_reduced_due.set(Some(due + interval * steps));
        } else {
            self.next_reduced_due.set(None);

            match self.last_time.get() {
                None => {
                    self.last_time.set(Some(now));

                    return false;
                }
                Some(prev) if now <= prev => return false,
                Some(prev) => {
                    let dt = (now - prev).max(0.0);

                    self.elapsed.set(self.elapsed.get() + dt);
                    self.last_time.set(Some(now));
                }
            }
        }

        let (sampled, still_animating) = self
            .timeline
            .sample_playback(self.elapsed.get(), self.playback);

        if !still_animating {
            self.running.set(false);
        }

        if self.value.peek() != sampled {
            self.value.set(sampled);

            return true;
        }

        false
    }

    fn wake(&self) -> TimelineWake {
        if !self.is_active() {
            return TimelineWake::Idle;
        }

        if let Some(interval) = self.reduced_interval() {
            let now = frame_time();
            let due = self.next_reduced_due.get().unwrap_or_else(|| {
                if now.is_finite() {
                    now + interval
                } else {
                    interval
                }
            });

            TimelineWake::At(due)
        } else {
            TimelineWake::NextFrame
        }
    }
}

impl<T: Interpolate + PartialEq + 'static> ViewNode for ValueKeyframeAnimator<T> {
    fn lower(&self, context: &LowerContext) -> ElementId {
        let initial_paused = untrack(|| self.paused.get(context.environment()));
        let initial_reduced = untrack(|| context.environment().get::<ReducedMotionKey>());
        let initial_active = match &self.mode {
            PhaseTriggerMode::AutoPlay | PhaseTriggerMode::OnChange(_) => true,
            PhaseTriggerMode::WhileActive(prop) => untrack(|| prop.get(context.environment())),
        };
        let auto_start = match &self.mode {
            PhaseTriggerMode::AutoPlay => true,
            PhaseTriggerMode::OnChange(_) => false,
            PhaseTriggerMode::WhileActive(_) => initial_active,
        };
        let (initial_value, initial_running) = if auto_start {
            self.timeline.sample_playback(0.0, self.playback)
        } else {
            (self.timeline.initial().clone(), false)
        };
        let now = frame_time();
        let value = State::new(initial_value);
        let shared = Rc::new(ValueKeyframeShared {
            timeline: self.timeline.clone(),
            playback: self.playback,
            reduced_policy: self.reduced_motion,
            running: Cell::new(initial_running),
            elapsed: Cell::new(0.0),
            last_time: Cell::new(
                (initial_running && !initial_paused && now.is_finite()).then_some(now),
            ),
            next_reduced_due: Cell::new(None),
            paused: Cell::new(initial_paused),
            active_gate: Cell::new(initial_active),
            reduced_motion: Cell::new(initial_reduced),
            visible: Cell::new(true),
            value,
        });

        let wake_shared = shared.clone();
        let inspect_shared = shared.clone();
        let id = context.tree().insert(ScheduledElement {
            name: "ValueKeyframeAnimator",
            wake: Rc::new(move || wake_shared.wake()),
            describe: Rc::new(move |out| {
                out.property(
                    "duration",
                    format!("{:.2}s", inspect_shared.timeline.duration()),
                );
                out.property("elapsed", format!("{:.2}s", inspect_shared.elapsed.get()));

                if matches!(inspect_shared.wake(), TimelineWake::NextFrame) {
                    out.badges.animating = true;
                }
            }),
        });

        let tick_shared = shared.clone();

        context.tree().register_frame_tick(
            id,
            Rc::new(move |visible| tick_shared.advance(frame_time(), visible)),
        );

        let paused_shared = shared.clone();

        context.bind_as(
            id,
            "paused",
            self.paused.clone(),
            move |_: &mut ScheduledElement, paused| {
                if paused_shared.paused.replace(paused) == paused {
                    return Change::None;
                }

                paused_shared.advance(frame_time(), paused_shared.visible.get());

                Change::Paint
            },
        );

        let reduced_shared = shared.clone();
        let reduced_prop = Prop::from_environment(|env| env.get::<ReducedMotionKey>());

        context.bind_as(
            id,
            "reduced_motion",
            reduced_prop,
            move |_: &mut ScheduledElement, reduced| {
                if reduced_shared.reduced_motion.replace(reduced) == reduced {
                    return Change::None;
                }

                reduced_shared.advance(frame_time(), reduced_shared.visible.get());

                Change::Paint
            },
        );

        match &self.mode {
            PhaseTriggerMode::AutoPlay => {}
            PhaseTriggerMode::OnChange(make_watcher) => {
                let mut watcher = make_watcher();
                let tree = context.tree().downgrade();
                let trigger_shared = shared.clone();

                effect(move || {
                    if watcher()
                        && let Some(tree) = tree.upgrade()
                    {
                        trigger_shared.restart(frame_time());
                        tree.invalidate_paint(id);
                    }
                });
            }
            PhaseTriggerMode::WhileActive(active_prop) => {
                let initialized = Rc::new(Cell::new(false));
                let active_shared = shared.clone();

                context.bind_as(
                    id,
                    "active",
                    active_prop.clone(),
                    move |_: &mut ScheduledElement, active| {
                        let first_run = !initialized.replace(true);

                        if !first_run && active_shared.active_gate.get() == active {
                            return Change::None;
                        }

                        active_shared.active_gate.set(active);

                        if active {
                            if !first_run {
                                active_shared.restart(frame_time());
                            }
                        } else {
                            active_shared.reset();
                        }

                        Change::Paint
                    },
                );
            }
        }

        let value_signal = Signal::from(value);
        let content = self.content.clone();

        mount_reactive_content(context, id, Rc::new(move || content(value_signal)));

        id
    }
}

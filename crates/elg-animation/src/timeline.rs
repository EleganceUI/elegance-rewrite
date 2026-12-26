//! Scheduled frame clocks and multi-phase animation drivers.
//!
//! [`TimelineClock`] drives periodic and per-frame schedules (used by `TimelineView`) without
//! drifting or jumping across paused intervals, and reports exact wake requests via
//! [`TimelineWake`] so windows stay idle when nothing needs a frame.
//!
//! [`PhaseClock`] advances discrete multi-phase sequences with configurable dwell times,
//! repeating, autoreversing, pausing, and reduced-motion handling.

use crate::keyframes::KeyframePlayback;
use crate::spring::finite_duration;

/// Shortest fixed interval accepted by [`TimelineSchedule::periodic`] and
/// [`ReducedMotionPolicy::Periodic`], in seconds (1 millisecond).
pub const MIN_TIMELINE_INTERVAL: f64 = 0.001;

/// Small tolerance in seconds for floating-point interval comparisons (1 nanosecond).
const TIME_EPSILON: f64 = 1e-9;

/// How a timeline or phase animator behaves when reduced motion is enabled in the environment.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ReducedMotionPolicy {
    /// Pause continuous per-frame animations under reduced motion; periodic schedules keep ticking.
    #[default]
    PauseAnimation,
    /// Pause all updates under reduced motion, including periodic schedules.
    PauseAll,
    /// Step at a fixed interval in seconds (clamped to at least 1 millisecond) under reduced
    /// motion.
    Periodic(f64),
    /// Keep running normally even when reduced motion is enabled.
    RunNormally,
}

/// When a timeline advances its clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimelineSchedule {
    /// Advances on display frames while active, optionally throttled by `minimum_interval`.
    Animation {
        minimum_interval: Option<f64>,
        reduced_motion: ReducedMotionPolicy,
    },
    /// Advances on a fixed `interval` in seconds without requesting frames between ticks.
    Periodic {
        interval: f64,
        reduced_motion: ReducedMotionPolicy,
    },
}

impl Default for TimelineSchedule {
    fn default() -> Self {
        Self::animation()
    }
}

impl TimelineSchedule {
    /// Per-frame animation schedule paced by the display clock.
    pub const fn animation() -> Self {
        Self::Animation {
            minimum_interval: None,
            reduced_motion: ReducedMotionPolicy::PauseAnimation,
        }
    }

    /// Fixed-interval periodic schedule, in seconds (clamped to at least 1 millisecond).
    pub fn periodic(interval: f64) -> Self {
        Self::Periodic {
            interval: sanitize_interval(interval),
            reduced_motion: ReducedMotionPolicy::PauseAnimation,
        }
    }

    /// Sets the minimum interval in seconds between ticks. On an animation schedule this throttles
    /// updates to at most once per `seconds`; on a periodic schedule it replaces the period.
    pub fn minimum_interval(self, seconds: f64) -> Self {
        let clamped = sanitize_optional_interval(seconds);

        match self {
            Self::Animation { reduced_motion, .. } => Self::Animation {
                minimum_interval: clamped,
                reduced_motion,
            },
            Self::Periodic { reduced_motion, .. } => Self::Periodic {
                interval: clamped.unwrap_or(MIN_TIMELINE_INTERVAL),
                reduced_motion,
            },
        }
    }

    /// Sets how this schedule behaves when reduced motion is enabled.
    pub const fn reduced_motion(self, policy: ReducedMotionPolicy) -> Self {
        match self {
            Self::Animation {
                minimum_interval, ..
            } => Self::Animation {
                minimum_interval,
                reduced_motion: policy,
            },
            Self::Periodic { interval, .. } => Self::Periodic {
                interval,
                reduced_motion: policy,
            },
        }
    }

    fn effective_mode(self, active: bool, reduced_motion_enabled: bool) -> EffectiveMode {
        if !active {
            return EffectiveMode::Paused;
        }

        let (base, policy) = match self {
            Self::Animation {
                minimum_interval,
                reduced_motion,
            } => {
                let mode = match minimum_interval.and_then(sanitize_optional_interval) {
                    Some(interval) => EffectiveMode::Interval(interval, TimelineCadence::Live),
                    None => EffectiveMode::PerFrame,
                };
                (mode, reduced_motion)
            }
            Self::Periodic {
                interval,
                reduced_motion,
            } => (
                EffectiveMode::Interval(sanitize_interval(interval), TimelineCadence::Periodic),
                reduced_motion,
            ),
        };

        if !reduced_motion_enabled {
            return base;
        }

        match policy {
            ReducedMotionPolicy::RunNormally => base,
            ReducedMotionPolicy::PauseAll => EffectiveMode::Paused,
            ReducedMotionPolicy::PauseAnimation => match self {
                Self::Animation { .. } => EffectiveMode::Paused,
                Self::Periodic { .. } => base,
            },
            ReducedMotionPolicy::Periodic(interval) => {
                EffectiveMode::Interval(sanitize_interval(interval), TimelineCadence::Periodic)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EffectiveMode {
    Paused,
    PerFrame,
    Interval(f64, TimelineCadence),
}

impl EffectiveMode {
    const fn cadence(self) -> TimelineCadence {
        match self {
            Self::Paused => TimelineCadence::Paused,
            Self::PerFrame => TimelineCadence::Live,
            Self::Interval(_, cadence) => cadence,
        }
    }
}

/// The effective cadence at which a timeline is currently running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineCadence {
    /// Updating on the display animation clock.
    Live,
    /// Updating on a fixed periodic interval.
    Periodic,
    /// Not advancing (paused, hidden, or paused by reduced motion).
    Paused,
}

/// A snapshot of timeline clock state for one scheduled update.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineSample {
    /// Frame clock timestamp in seconds.
    pub time: f64,
    /// Active elapsed seconds since start, excluding paused and hidden durations.
    pub elapsed: f64,
    /// Seconds elapsed since the previous scheduled tick (`0.0` on initial start or resume).
    pub delta: f64,
    /// Monotonic tick counter (`0` on start, incremented on each scheduled tick).
    pub tick: u64,
    /// Current effective cadence.
    pub cadence: TimelineCadence,
}

/// What the window's frame scheduler should do after painting a time-driven view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimelineWake {
    /// Do not request another frame (zero idle wakeups).
    Idle,
    /// Request the next display frame immediately (`DisplayList::animating = true`).
    NextFrame,
    /// Wake the window at the given frame-clock timestamp (`DisplayList::wake_at`).
    At(f64),
}

/// State machine driving a [`TimelineSchedule`] against the frame clock.
#[derive(Debug, Clone)]
pub struct TimelineClock {
    schedule: TimelineSchedule,
    sample: TimelineSample,
    last_time: f64,
    next_due: Option<f64>,
    running: bool,
    mode: EffectiveMode,
}

impl TimelineClock {
    /// Creates a clock starting at `start_time` seconds.
    pub fn new(
        schedule: TimelineSchedule,
        start_time: f64,
        active: bool,
        reduced_motion: bool,
    ) -> Self {
        let now = finite_time(start_time);
        let mode = schedule.effective_mode(active, reduced_motion);
        let running = mode != EffectiveMode::Paused;
        let next_due = match mode {
            EffectiveMode::Interval(interval, _) => Some(now + interval),
            EffectiveMode::Paused | EffectiveMode::PerFrame => None,
        };

        Self {
            schedule,
            sample: TimelineSample {
                time: now,
                elapsed: 0.0,
                delta: 0.0,
                tick: 0,
                cadence: mode.cadence(),
            },
            last_time: now,
            next_due,
            running,
            mode,
        }
    }

    /// The current [`TimelineSample`].
    pub const fn sample(&self) -> TimelineSample {
        self.sample
    }

    /// The configured [`TimelineSchedule`].
    pub const fn schedule(&self) -> TimelineSchedule {
        self.schedule
    }

    /// Replaces the schedule and re-synchronizes the next wake deadline for `now`.
    pub fn set_schedule(
        &mut self,
        schedule: TimelineSchedule,
        now: f64,
        active: bool,
        reduced_motion: bool,
    ) -> bool {
        if self.schedule == schedule {
            return false;
        }

        self.schedule = schedule;
        self.advance(now, active, reduced_motion)
    }

    /// Advances the clock for `now` seconds. Returns `true` if [`sample`](Self::sample) changed.
    pub fn advance(&mut self, now: f64, active: bool, reduced_motion: bool) -> bool {
        if !now.is_finite() {
            return false;
        }

        let mode = self.schedule.effective_mode(active, reduced_motion);

        if mode == EffectiveMode::Paused {
            self.running = false;
            self.next_due = None;
            self.mode = mode;

            if self.sample.cadence != TimelineCadence::Paused {
                self.sample.cadence = TimelineCadence::Paused;
                self.sample.delta = 0.0;

                return true;
            }

            return false;
        }

        // Resuming from pause or hidden: rebase the anchor without jumping `elapsed`.
        if !self.running {
            self.running = true;
            self.mode = mode;
            self.last_time = now;
            self.sample.time = now;
            self.sample.delta = 0.0;
            self.sample.cadence = mode.cadence();
            self.next_due = match mode {
                EffectiveMode::Interval(interval, _) => Some(now + interval),
                EffectiveMode::PerFrame | EffectiveMode::Paused => None,
            };

            return true;
        }

        let mode_changed = self.mode != mode;

        if mode_changed {
            self.mode = mode;
            self.sample.cadence = mode.cadence();
            self.next_due = match mode {
                EffectiveMode::Interval(interval, _) => Some(self.last_time + interval),
                EffectiveMode::PerFrame | EffectiveMode::Paused => None,
            };
        }

        match mode {
            EffectiveMode::Paused => unreachable!("handled above"),
            EffectiveMode::PerFrame => {
                if now <= self.last_time {
                    return mode_changed;
                }

                let dt = (now - self.last_time).max(0.0);

                self.last_time = now;
                self.sample.time = now;
                self.sample.elapsed += dt;
                self.sample.delta = dt;
                self.sample.tick = self.sample.tick.saturating_add(1);
                self.sample.cadence = TimelineCadence::Live;

                true
            }
            EffectiveMode::Interval(interval, cadence) => {
                let due = self.next_due.unwrap_or(self.last_time + interval);

                if now + TIME_EPSILON < due {
                    self.next_due = Some(due);

                    return mode_changed;
                }

                let dt = (now - self.last_time).max(0.0);
                let steps = ((now + TIME_EPSILON - due) / interval).floor().max(0.0) + 1.0;

                self.next_due = Some(due + interval * steps);
                self.last_time = now;
                self.sample.time = now;
                self.sample.elapsed += dt;
                self.sample.delta = dt;
                self.sample.tick = self.sample.tick.saturating_add(1);
                self.sample.cadence = cadence;

                true
            }
        }
    }

    /// What wake request should be emitted during paint for the current state.
    pub fn wake(&self, active: bool, reduced_motion: bool) -> TimelineWake {
        match self.schedule.effective_mode(active, reduced_motion) {
            EffectiveMode::Paused => TimelineWake::Idle,
            EffectiveMode::PerFrame => TimelineWake::NextFrame,
            EffectiveMode::Interval(interval, _) => {
                TimelineWake::At(self.next_due.unwrap_or(self.last_time + interval))
            }
        }
    }
}

/// Outcome of advancing a [`PhaseClock`] on a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhaseStep {
    /// Index of the new active phase (`0..phase_count`).
    pub index: usize,
    /// Whether the transition should be animated (false when reduced motion steps instantaneously).
    pub animated: bool,
}

/// Pure state machine driving discrete multi-phase sequences (`PhaseAnimator`).
#[derive(Debug, Clone)]
pub struct PhaseClock {
    phase_count: usize,
    playback: KeyframePlayback,
    reduced_motion: ReducedMotionPolicy,
    index: usize,
    forward: bool,
    completed_plays: i32,
    running: bool,
    /// Pending initial transition after mount/trigger before the first step has fired.
    needs_first_step: bool,
    /// Frame clock timestamp at which the next phase transition should occur.
    next_step_at: Option<f64>,
    /// Remaining wait time preserved while paused or hidden.
    paused_remaining: Option<f64>,
    /// Last frame time at which a zero-duration step fired (prevents spinning in one frame).
    last_step_time: Option<f64>,
}

impl PhaseClock {
    /// Creates a phase clock for `phase_count` phases. If `auto_start` is true and there are at
    /// least two phases, the sequence starts from phase `0` and steps after `delay + initial_dwell`.
    pub fn new(
        phase_count: usize,
        playback: KeyframePlayback,
        reduced_motion: ReducedMotionPolicy,
        auto_start: bool,
        start_time: f64,
        initial_dwell: f64,
    ) -> Self {
        let mut clock = Self {
            phase_count,
            playback: KeyframePlayback {
                delay: finite_duration(playback.delay),
                plays: playback.plays,
                autoreverses: playback.autoreverses,
            },
            reduced_motion,
            index: 0,
            forward: true,
            completed_plays: 0,
            running: false,
            needs_first_step: false,
            next_step_at: None,
            paused_remaining: None,
            last_step_time: None,
        };

        if auto_start && phase_count >= 2 {
            clock.start_from_zero(start_time, initial_dwell);
        }

        clock
    }

    /// Current phase index (`0` if `phase_count == 0`).
    pub const fn index(&self) -> usize {
        self.index
    }

    /// Whether the phase sequence is still running (has future transitions).
    pub const fn is_running(&self) -> bool {
        self.running
    }

    /// Starts or restarts the sequence from phase `0` at `now`.
    pub fn trigger(&mut self, now: f64, initial_dwell: f64) {
        if self.phase_count < 2 {
            self.running = false;
            self.next_step_at = None;
            self.paused_remaining = None;

            return;
        }

        self.start_from_zero(now, initial_dwell);
    }

    /// Stops playback and resets to phase `0`. Returns `true` if the index changed.
    pub fn reset(&mut self) -> bool {
        let changed = self.index != 0;

        self.index = 0;
        self.forward = true;
        self.completed_plays = 0;
        self.running = false;
        self.needs_first_step = false;
        self.next_step_at = None;
        self.paused_remaining = None;
        self.last_step_time = None;

        changed
    }

    fn start_from_zero(&mut self, now: f64, initial_dwell: f64) {
        let now = finite_time(now);
        let wait = self.playback.delay + finite_duration(initial_dwell);

        self.index = 0;
        self.forward = true;
        self.completed_plays = 0;
        self.running = true;
        self.needs_first_step = wait <= 0.0;
        self.next_step_at = Some(now + wait);
        self.paused_remaining = None;
        self.last_step_time = None;
    }

    fn is_paused_by_reduced_motion(&self, reduced_motion_enabled: bool) -> bool {
        reduced_motion_enabled
            && matches!(
                self.reduced_motion,
                ReducedMotionPolicy::PauseAnimation | ReducedMotionPolicy::PauseAll
            )
    }

    fn reduced_motion_interval(&self, reduced_motion_enabled: bool) -> Option<f64> {
        if !reduced_motion_enabled {
            return None;
        }

        match self.reduced_motion {
            ReducedMotionPolicy::Periodic(interval) => Some(sanitize_interval(interval)),
            _ => None,
        }
    }

    /// Advances the phase clock for `now` seconds.
    ///
    /// `step_duration(next_index)` returns the total duration (animation + dwell) in seconds that
    /// should elapse after transitioning into `next_index` before advancing again.
    pub fn advance(
        &mut self,
        now: f64,
        active: bool,
        reduced_motion_enabled: bool,
        step_duration: impl FnOnce(usize) -> f64,
    ) -> Option<PhaseStep> {
        if !self.running || self.phase_count < 2 || !now.is_finite() {
            return None;
        }

        let paused = !active || self.is_paused_by_reduced_motion(reduced_motion_enabled);

        if paused {
            if let Some(due) = self.next_step_at.take() {
                self.paused_remaining = Some((due - now).max(0.0));
            }

            return None;
        }

        // Resuming from pause or hidden: restore remaining time before the next step.
        if let Some(remaining) = self.paused_remaining.take() {
            self.next_step_at = Some(now + remaining);

            if remaining > 0.0 {
                return None;
            }
        }

        let due = self.next_step_at?;

        if !self.needs_first_step && now + TIME_EPSILON < due {
            return None;
        }

        // Avoid advancing more than once on the exact same timestamp for zero-duration steps.
        if self
            .last_step_time
            .is_some_and(|last| (now - last).abs() <= TIME_EPSILON)
        {
            return None;
        }

        self.needs_first_step = false;
        self.last_step_time = Some(now);

        let (next_index, finished_after_step) = self.compute_next_phase();

        self.index = next_index;

        let reduced_interval = self.reduced_motion_interval(reduced_motion_enabled);
        let animated = reduced_interval.is_none();

        if finished_after_step {
            self.running = false;
            self.next_step_at = None;
        } else {
            let duration =
                reduced_interval.unwrap_or_else(|| finite_duration(step_duration(next_index)));

            self.next_step_at = Some(now + duration);
        }

        Some(PhaseStep {
            index: next_index,
            animated,
        })
    }

    fn compute_next_phase(&mut self) -> (usize, bool) {
        let last = self.phase_count - 1;

        if self.playback.autoreverses {
            let next = if self.forward {
                self.index + 1
            } else {
                self.index.saturating_sub(1)
            };

            let reached_end = (self.forward && next == last) || (!self.forward && next == 0);

            if reached_end {
                self.forward = !self.forward;
                self.completed_plays = self.completed_plays.saturating_add(1);
            }

            let finished = self.playback.plays > 0 && self.completed_plays >= self.playback.plays;

            (next, finished)
        } else {
            let next = (self.index + 1) % self.phase_count;

            if next == 0 {
                self.completed_plays = self.completed_plays.saturating_add(1);
            }

            let finished = self.playback.plays > 0 && self.completed_plays >= self.playback.plays;

            (next, finished)
        }
    }

    /// Wake request for the current frame.
    pub fn wake(&self, now: f64, active: bool, reduced_motion_enabled: bool) -> TimelineWake {
        if !self.running
            || self.phase_count < 2
            || !active
            || self.is_paused_by_reduced_motion(reduced_motion_enabled)
        {
            return TimelineWake::Idle;
        }

        let Some(due) = self.next_step_at else {
            return TimelineWake::Idle;
        };

        if self.needs_first_step || (now.is_finite() && due <= now + TIME_EPSILON) {
            TimelineWake::NextFrame
        } else {
            TimelineWake::At(due)
        }
    }
}

fn finite_time(seconds: f64) -> f64 {
    if seconds.is_finite() { seconds } else { 0.0 }
}

fn sanitize_interval(seconds: f64) -> f64 {
    if seconds.is_finite() && seconds > 0.0 {
        seconds.max(MIN_TIMELINE_INTERVAL)
    } else {
        1.0
    }
}

fn sanitize_optional_interval(seconds: f64) -> Option<f64> {
    if seconds.is_finite() && seconds > 0.0 {
        Some(seconds.max(MIN_TIMELINE_INTERVAL))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn animation_clock_advances_every_frame_and_pauses_without_elapsed_jump() {
        let mut clock = TimelineClock::new(TimelineSchedule::animation(), 10.0, true, false);

        assert_eq!(clock.sample().tick, 0);
        assert!(near(clock.sample().time, 10.0));
        assert!(near(clock.sample().elapsed, 0.0));
        assert_eq!(clock.wake(true, false), TimelineWake::NextFrame);

        // Same timestamp is a no-op.
        assert!(!clock.advance(10.0, true, false));

        // Normal frame step.
        assert!(clock.advance(10.5, true, false));
        assert_eq!(clock.sample().tick, 1);
        assert!(near(clock.sample().elapsed, 0.5));
        assert!(near(clock.sample().delta, 0.5));

        // Pausing stops wakeups and sets cadence to Paused.
        assert!(clock.advance(11.0, false, false));
        assert_eq!(clock.sample().cadence, TimelineCadence::Paused);
        assert_eq!(clock.wake(false, false), TimelineWake::Idle);
        assert!(!clock.advance(15.0, false, false));

        // Resuming rebases without jumping elapsed time.
        assert!(clock.advance(20.0, true, false));
        assert_eq!(clock.sample().cadence, TimelineCadence::Live);
        assert!(near(clock.sample().elapsed, 0.5));
        assert!(near(clock.sample().delta, 0.0));
        assert!(near(clock.sample().time, 20.0));

        assert!(clock.advance(20.25, true, false));
        assert!(near(clock.sample().elapsed, 0.75));
        assert!(near(clock.sample().delta, 0.25));
    }

    #[test]
    fn periodic_clock_wakes_only_at_interval_and_ignores_early_frames() {
        let mut clock = TimelineClock::new(TimelineSchedule::periodic(1.0), 100.0, true, false);

        assert_eq!(clock.wake(true, false), TimelineWake::At(101.0));
        assert_eq!(clock.sample().cadence, TimelineCadence::Periodic);

        // Intermediate unrelated frame does not tick.
        assert!(!clock.advance(100.4, true, false));
        assert_eq!(clock.sample().tick, 0);
        assert_eq!(clock.wake(true, false), TimelineWake::At(101.0));

        // Exact tick boundary fires once and schedules next tick at 102.0.
        assert!(clock.advance(101.0, true, false));
        assert_eq!(clock.sample().tick, 1);
        assert!(near(clock.sample().elapsed, 1.0));
        assert_eq!(clock.wake(true, false), TimelineWake::At(102.0));

        // Missed multiple intervals coalesces into one tick and snaps next wake cleanly.
        assert!(clock.advance(104.2, true, false));
        assert_eq!(clock.sample().tick, 2);
        assert!(near(clock.sample().elapsed, 4.2));
        assert_eq!(clock.wake(true, false), TimelineWake::At(105.0));
    }

    #[test]
    fn reduced_motion_policies_pause_slow_or_allow_schedules() {
        // Default PauseAnimation pauses animation schedules but allows periodic clocks.
        let mut anim = TimelineClock::new(TimelineSchedule::animation(), 0.0, true, true);
        assert_eq!(anim.sample().cadence, TimelineCadence::Paused);
        assert_eq!(anim.wake(true, true), TimelineWake::Idle);
        assert!(!anim.advance(1.0, true, true));

        let mut clock = TimelineClock::new(TimelineSchedule::periodic(1.0), 0.0, true, true);
        assert_eq!(clock.sample().cadence, TimelineCadence::Periodic);
        assert_eq!(clock.wake(true, true), TimelineWake::At(1.0));
        assert!(clock.advance(1.0, true, true));

        // PauseAll pauses periodic clocks too.
        let paused_clock = TimelineClock::new(
            TimelineSchedule::periodic(1.0).reduced_motion(ReducedMotionPolicy::PauseAll),
            0.0,
            true,
            true,
        );
        assert_eq!(paused_clock.wake(true, true), TimelineWake::Idle);

        // Periodic fallback slows animation schedules to the fallback interval.
        let mut slowed = TimelineClock::new(
            TimelineSchedule::animation().reduced_motion(ReducedMotionPolicy::Periodic(0.5)),
            0.0,
            true,
            true,
        );
        assert_eq!(slowed.wake(true, true), TimelineWake::At(0.5));
        assert!(!slowed.advance(0.25, true, true));
        assert!(slowed.advance(0.5, true, true));
        assert_eq!(slowed.sample().tick, 1);

        // RunNormally keeps animation live under reduced motion.
        let live = TimelineClock::new(
            TimelineSchedule::animation().reduced_motion(ReducedMotionPolicy::RunNormally),
            0.0,
            true,
            true,
        );
        assert_eq!(live.wake(true, true), TimelineWake::NextFrame);
    }

    #[test]
    fn phase_clock_cycles_pauses_and_completes_finite_plays() {
        let playback = KeyframePlayback {
            delay: 0.0,
            plays: 1,
            autoreverses: false,
        };
        let mut clock = PhaseClock::new(
            3,
            playback,
            ReducedMotionPolicy::PauseAnimation,
            false,
            0.0,
            0.0,
        );

        assert!(!clock.is_running());
        assert_eq!(clock.wake(0.0, true, false), TimelineWake::Idle);

        // Trigger at t = 1.0: immediately steps 0 -> 1.
        clock.trigger(1.0, 0.0);
        assert_eq!(clock.wake(1.0, true, false), TimelineWake::NextFrame);

        let step1 = clock.advance(1.0, true, false, |_| 0.5).expect("step 1");
        assert_eq!(step1.index, 1);
        assert!(step1.animated);
        assert_eq!(clock.wake(1.0, true, false), TimelineWake::At(1.5));

        // Pause at t = 1.2 (0.3s remaining), resume at t = 5.0 -> due at 5.3.
        assert!(clock.advance(1.2, false, false, |_| 0.5).is_none());
        assert_eq!(clock.wake(1.2, false, false), TimelineWake::Idle);
        assert!(clock.advance(5.0, true, false, |_| 0.5).is_none());
        assert_eq!(clock.wake(5.0, true, false), TimelineWake::At(5.3));

        // Step 1 -> 2 at t = 5.3.
        let step2 = clock.advance(5.3, true, false, |_| 0.5).expect("step 2");
        assert_eq!(step2.index, 2);

        // Final step 2 -> 0 at t = 5.8 finishes the single play.
        let step3 = clock.advance(5.8, true, false, |_| 0.5).expect("step 3");
        assert_eq!(step3.index, 0);
        assert!(!clock.is_running());
        assert_eq!(clock.wake(5.8, true, false), TimelineWake::Idle);
    }

    #[test]
    fn phase_clock_autoreverses_and_handles_non_finite_inputs() {
        let playback = KeyframePlayback {
            delay: f64::NAN,
            plays: 2,
            autoreverses: true,
        };
        let mut clock = PhaseClock::new(
            3,
            playback,
            ReducedMotionPolicy::PauseAnimation,
            true,
            f64::NAN,
            f64::INFINITY,
        );

        let s1 = clock.advance(0.0, true, false, |_| 1.0).unwrap();
        let s2 = clock.advance(1.0, true, false, |_| 1.0).unwrap();
        let s3 = clock.advance(2.0, true, false, |_| 1.0).unwrap();
        let s4 = clock.advance(3.0, true, false, |_| 1.0).unwrap();

        assert_eq!([s1.index, s2.index, s3.index, s4.index], [1, 2, 1, 0]);
        assert!(!clock.is_running());
        assert_eq!(clock.wake(3.0, true, false), TimelineWake::Idle);
    }
}

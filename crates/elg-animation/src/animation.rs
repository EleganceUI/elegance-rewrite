//! Animation curves: how far along an animation is after a given time.

use crate::spring::{PlaybackPosition, PlaybackSchedule, Spring, finite_duration};
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Curve {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Spring,
    Custom,
}

/// Maximum duration used when an animation is adapted for reduced motion, in seconds.
pub const REDUCED_MOTION_DURATION: f64 = 0.12;

/// A description of how a value moves from where it is to where it is going.
///
/// Cloning is cheap: a custom curve is shared.
#[derive(Clone)]
pub struct Animation {
    curve: Curve,
    /// Seconds, or a spring's response time.
    duration: f64,
    damping: f64,
    delay: f64,
    /// How many times it plays; negative plays forever.
    plays: i32,
    autoreverses: bool,
    respects_reduced_motion: bool,
    custom: Option<Rc<dyn Fn(f64) -> f64>>,
}

impl std::fmt::Debug for Animation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Animation")
            .field("curve", &self.curve)
            .field("duration", &self.duration)
            .field("damping", &self.damping)
            .field("delay", &self.delay)
            .field("plays", &self.plays)
            .field("autoreverses", &self.autoreverses)
            .field("respects_reduced_motion", &self.respects_reduced_motion)
            .finish_non_exhaustive()
    }
}

/// The y of the cubic Bézier through (0,0), (x1,y1), (x2,y2), (1,1) at `x`, found by bisection.
fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let sample = |a1: f64, a2: f64, t: f64| {
        let u = 1.0 - t;
        3.0 * u * u * t * a1 + 3.0 * u * t * t * a2 + t * t * t
    };
    let (mut low, mut high, mut t) = (0.0, 1.0, x);
    for _ in 0..24 {
        let current = sample(x1, x2, t);
        if (current - x).abs() < 1e-6 {
            break;
        }
        if current < x {
            low = t;
        } else {
            high = t;
        }
        t = (low + high) / 2.0;
    }
    sample(y1, y2, t)
}

impl Animation {
    fn new(curve: Curve, duration: f64) -> Self {
        Self {
            curve,
            duration,
            damping: 1.0,
            delay: 0.0,
            plays: 1,
            autoreverses: false,
            respects_reduced_motion: true,
            custom: None,
        }
    }

    /// Constant speed over `duration` seconds.
    pub fn linear(duration: f64) -> Self {
        Self::new(Curve::Linear, finite_duration(duration))
    }

    /// Starts slowly, over `duration` seconds.
    pub fn ease_in(duration: f64) -> Self {
        Self::new(Curve::EaseIn, finite_duration(duration))
    }

    /// Ends slowly, over `duration` seconds.
    pub fn ease_out(duration: f64) -> Self {
        Self::new(Curve::EaseOut, finite_duration(duration))
    }

    /// Starts and ends slowly, over `duration` seconds.
    pub fn ease_in_out(duration: f64) -> Self {
        Self::new(Curve::EaseInOut, finite_duration(duration))
    }

    /// A damped spring. `response` is the period of its undamped swing in seconds; a `damping` of
    /// 1 settles without overshoot, less overshoots. Both are clamped to sensible finite ranges,
    /// and a non-finite response or damping becomes 0.5 or 0.825.
    pub fn spring(response: f64, damping: f64) -> Self {
        let spring = Spring::new(response, damping);

        Self {
            damping: spring.damping,
            ..Self::new(Curve::Spring, spring.response)
        }
    }

    /// A spring that settles without overshoot, with the given response.
    pub fn smooth(response: f64) -> Self {
        Self::spring(response, 1.0)
    }

    /// Maps the fraction of `duration` elapsed to progress with `curve`. A result that is not
    /// finite is replaced by the fraction itself.
    pub fn custom(curve: impl Fn(f64) -> f64 + 'static, duration: f64) -> Self {
        Self {
            custom: Some(Rc::new(curve)),
            ..Self::new(Curve::Custom, finite_duration(duration))
        }
    }

    /// A cubic Bézier timing curve, like CSS `cubic-bezier`. The x values are limited to 0..=1.
    /// If any value is not finite the curve is linear.
    pub fn timing_curve(x1: f64, y1: f64, x2: f64, y2: f64, duration: f64) -> Self {
        if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
            return Self::linear(duration);
        }
        let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
        Self::custom(move |x| cubic_bezier(x1, y1, x2, y2, x), duration)
    }

    /// Waits `seconds` before starting. Delays add up; a delay that is not finite (or would
    /// overflow) counts as zero.
    pub fn delay(mut self, seconds: f64) -> Self {
        if seconds.is_finite() {
            let next = self.delay + seconds;
            if next.is_finite() {
                self.delay = next;
            }
        }
        self
    }

    /// Plays `count` times (at least once), running backwards on every second play when
    /// `autoreverses` is set.
    pub fn repeat_count(mut self, count: i32, autoreverses: bool) -> Self {
        self.plays = count.max(1);
        self.autoreverses = autoreverses;
        self
    }

    /// Plays until the animation is replaced, running backwards on every second play when
    /// `autoreverses` is set.
    pub fn repeat_forever(mut self, autoreverses: bool) -> Self {
        self.plays = -1;
        self.autoreverses = autoreverses;
        self
    }

    /// Opts this animation out of automatic reduced-motion adaptation when `ignore` is true.
    pub fn ignores_reduced_motion(mut self, ignore: bool) -> Self {
        self.respects_reduced_motion = !ignore;
        self
    }

    /// Whether this animation should be shortened or replaced when reduced motion is enabled.
    pub fn respects_reduced_motion(&self) -> bool {
        self.respects_reduced_motion
    }

    /// A subtle, shortened form of this animation for reduced-motion environments: no delay,
    /// single play, and a gentle ease-out capped at [`REDUCED_MOTION_DURATION`]. Animations that
    /// opted out via [`ignores_reduced_motion`](Self::ignores_reduced_motion) are returned as-is.
    pub fn reduced(&self) -> Self {
        if !self.respects_reduced_motion {
            return self.clone();
        }

        let duration = self.duration.min(REDUCED_MOTION_DURATION);

        Self::ease_out(duration)
    }

    fn apply_curve(&self, x: f64) -> f64 {
        match self.curve {
            Curve::EaseIn => cubic_bezier(0.42, 0.0, 1.0, 1.0, x),
            Curve::EaseOut => cubic_bezier(0.0, 0.0, 0.58, 1.0, x),
            Curve::EaseInOut => cubic_bezier(0.42, 0.0, 0.58, 1.0, x),
            Curve::Custom => match &self.custom {
                Some(curve) => {
                    let y = curve(x);
                    if y.is_finite() { y } else { x }
                }
                None => x,
            },
            Curve::Linear | Curve::Spring => x,
        }
    }

    fn play_progress(&self, t: f64) -> f64 {
        if !t.is_finite() {
            return if t.is_sign_positive() { 1.0 } else { 0.0 };
        }
        if self.curve != Curve::Spring {
            if self.duration <= 0.0 || t >= self.duration {
                return 1.0;
            }
            return self.apply_curve(t / self.duration);
        }
        Spring::new(self.duration, self.damping).progress(t)
    }

    fn play_length(&self) -> f64 {
        if self.curve != Curve::Spring {
            return self.duration;
        }
        Spring::new(self.duration, self.damping).settle_duration()
    }

    fn schedule(&self) -> PlaybackSchedule {
        PlaybackSchedule {
            delay: self.delay,
            plays: self.plays,
            autoreverses: self.autoreverses,
        }
    }

    /// How far along the animation is `seconds` after it started: 0 at the start, 1 once it is
    /// done. Springs can overshoot 1, and a repeating animation runs backwards on every second
    /// play when it autoreverses. Panics if a custom curve does.
    pub fn progress(&self, seconds: f64) -> f64 {
        if seconds.is_nan() || seconds - self.delay <= 0.0 {
            return 0.0;
        }

        match self.schedule().position(seconds, self.play_length()) {
            PlaybackPosition::BeforeStart => 0.0,
            PlaybackPosition::SinglePlay { t, .. } => self.play_progress(t),
            PlaybackPosition::Cycle { local, reversed } => {
                let progress = self.play_progress(local);

                if reversed { 1.0 - progress } else { progress }
            }
            PlaybackPosition::Finished { at_start } => {
                if at_start {
                    0.0
                } else {
                    1.0
                }
            }
        }
    }

    /// Whether the animation is over `seconds` after it started. Never true for one that repeats
    /// forever.
    pub fn finished(&self, seconds: f64) -> bool {
        self.schedule().finished(seconds, self.play_length())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-4
    }

    fn peak(animation: &Animation, until: f64) -> f64 {
        (0..=(until * 1000.0) as u32)
            .map(|step| animation.progress(f64::from(step) / 1000.0))
            .fold(f64::MIN, f64::max)
    }

    #[test]
    fn timing_curves_run_from_zero_to_one_over_their_duration() {
        for animation in [
            Animation::linear(1.0),
            Animation::ease_in(1.0),
            Animation::ease_out(1.0),
            Animation::ease_in_out(1.0),
        ] {
            assert_eq!(animation.progress(0.0), 0.0);
            assert!(near(animation.progress(1.0), 1.0));
            assert!(!animation.finished(0.99) && animation.finished(1.0));
            let samples: Vec<f64> = (0..=100)
                .map(|i| animation.progress(f64::from(i) / 100.0))
                .collect();
            assert!(samples.windows(2).all(|w| w[1] >= w[0] - 1e-9));
        }
        assert!(near(Animation::linear(2.0).progress(0.5), 0.25));
        assert!(Animation::ease_in(1.0).progress(0.25) < 0.25);
        assert!(Animation::ease_out(1.0).progress(0.25) > 0.25);
    }

    #[test]
    fn custom_curves_map_elapsed_time_to_progress() {
        let squared = Animation::custom(|x| x * x, 2.0);
        assert!(near(squared.progress(1.0), 0.25));
        let broken = Animation::custom(|_| f64::NAN, 2.0);
        assert!(
            near(broken.progress(1.0), 0.5),
            "a curve that is not finite falls back to linear"
        );
        let bezier = Animation::timing_curve(0.25, 0.1, 0.25, 1.0, 1.0);
        assert!(near(bezier.progress(1.0), 1.0));
    }

    #[test]
    fn delay_holds_the_start() {
        let animation = Animation::linear(1.0).delay(0.5).delay(0.5);
        assert_eq!(animation.progress(0.9), 0.0);
        assert!(near(animation.progress(1.5), 0.5));
        assert!(
            Animation::linear(1.0)
                .delay(f64::NAN)
                .delay(f64::INFINITY)
                .progress(0.5)
                > 0.0
        );
    }

    #[test]
    fn springs_settle_at_the_target_and_damping_one_never_overshoots() {
        let bouncy = Animation::spring(0.5, 0.4);
        assert!(peak(&bouncy, 2.0) > 1.01);
        let smooth = Animation::smooth(0.5);
        assert!(peak(&smooth, 3.0) <= 1.0 + 1e-9);
        let overdamped = Animation::spring(0.5, 2.0);
        assert!(peak(&overdamped, 5.0) <= 1.0 + 1e-9);
        for animation in [&bouncy, &smooth, &overdamped] {
            let settled = animation.progress(20.0);
            assert!((settled - 1.0).abs() < 0.001);
            assert!(animation.finished(20.0) && !animation.finished(0.01));
        }
    }

    #[test]
    fn repeats_autoreverse_and_forever_never_finishes() {
        let animation = Animation::linear(1.0).repeat_count(3, true);
        assert!(near(animation.progress(0.5), 0.5));
        assert!(
            near(animation.progress(1.25), 0.75),
            "the second play runs backwards"
        );
        assert!(near(animation.progress(2.25), 0.25));
        assert_eq!(animation.progress(3.0), 1.0);
        assert!(animation.finished(3.0) && !animation.finished(2.9));
        let forever = Animation::linear(1.0).repeat_forever(false);
        assert!(!forever.finished(1e9));
        assert!(near(forever.progress(10.25), 0.25));
    }

    #[test]
    fn what_a_custom_curve_panics_with_propagates_from_progress() {
        let animation = Animation::custom(|_| panic!("curve failed"), 1.0);
        assert!(catch_unwind(AssertUnwindSafe(|| animation.progress(0.5))).is_err());
    }

    #[test]
    fn parameters_that_are_not_numbers_fall_back_to_ordinary_ones() {
        let animations = [
            Animation::linear(f64::NAN),
            Animation::spring(f64::NAN, f64::NAN),
            Animation::spring(f64::INFINITY, 0.5),
            Animation::spring(0.5, f64::NAN),
            Animation::timing_curve(f64::NAN, 0.0, 0.5, 1.0, 1.0),
            Animation::timing_curve(0.1, f64::INFINITY, 0.5, 1.0, 1.0),
        ];
        for animation in animations {
            for t in [0.0, 0.1, 0.5, 1.0, 100.0] {
                assert!(animation.progress(t).is_finite(), "{animation:?} at {t}");
            }
            assert!(animation.finished(100.0), "{animation:?}");
        }
        assert!(near(
            Animation::timing_curve(f64::NAN, 0.0, 0.5, 1.0, 1.0).progress(0.5),
            0.5
        ));
    }

    #[test]
    fn zero_duration_is_done_at_once() {
        let animation = Animation::linear(0.0);
        assert_eq!(animation.progress(0.001), 1.0);
        assert!(animation.finished(0.0));
    }

    #[test]
    fn non_finite_durations_times_delays_and_extreme_springs_stay_finite_and_finish() {
        let inf_damping = Animation::spring(0.5, f64::INFINITY);
        assert!(inf_damping.progress(0.25).is_finite());
        assert!(inf_damping.finished(100.0));

        let huge_damping = Animation::spring(0.5, 1e9);
        assert!(huge_damping.progress(10.0) > 0.0 && huge_damping.progress(10.0).is_finite());
        assert!(huge_damping.finished(1e6));

        let inf_dur = Animation::linear(f64::INFINITY).repeat_count(2, false);
        assert_eq!(inf_dur.progress(0.5), 1.0);
        assert!(inf_dur.finished(0.0));

        let overflow_delay = Animation::linear(1.0).delay(f64::MAX).delay(f64::MAX);
        assert!(overflow_delay.progress(f64::INFINITY).is_finite());
        assert!(overflow_delay.finished(f64::INFINITY));

        let cases = [
            Animation::linear(1.0),
            Animation::spring(0.5, 0.5),
            Animation::smooth(0.5),
            Animation::spring(0.5, 2.0),
            Animation::linear(1.0).repeat_forever(false),
        ];
        for anim in cases {
            for t in [f64::NAN, f64::NEG_INFINITY, f64::INFINITY] {
                assert!(anim.progress(t).is_finite(), "{anim:?} at {t}");
            }
        }
        assert!(Animation::spring(0.5, 0.5).finished(f64::INFINITY));
        assert!(
            !Animation::linear(1.0)
                .repeat_forever(false)
                .finished(f64::INFINITY)
        );
    }

    #[test]
    fn reduced_shortens_curves_removes_delay_and_respects_opt_out() {
        let slow = Animation::spring(0.8, 0.4).delay(0.5).repeat_count(3, true);
        let adapted = slow.reduced();

        assert!(slow.respects_reduced_motion());
        assert!(!adapted.finished(0.05));
        assert!(adapted.finished(REDUCED_MOTION_DURATION + 0.01));

        let opted_out = Animation::linear(1.0).ignores_reduced_motion(true);
        assert!(!opted_out.respects_reduced_motion());
        assert!(!opted_out.reduced().finished(0.5));
        assert!(opted_out.reduced().finished(1.0));
    }
}

//! Scroll momentum (exponential decay), velocity tracking, and rubber-band overscroll physics.

use crate::Spring;
use std::collections::VecDeque;

/// Exponential deceleration rate (1/s), equivalent to ~0.998 per millisecond.
pub const DEFAULT_DECAY_RATE: f64 = 2.0;

/// Velocity below which coasting comes to rest (points per second).
const STOP_VELOCITY: f64 = 10.0;

/// Position tolerance for settling a rubber-band spring snap-back (points).
const SETTLE_EPSILON: f64 = 0.25;

/// Velocity tolerance for settling a rubber-band spring snap-back (points per second).
const SETTLE_VELOCITY: f64 = 5.0;

/// Critically damped spring used for rubber-band snap-back and boundary bounce.
const BOUNCE_SPRING: Spring = Spring {
    response: 0.45,
    damping: 1.0,
};

/// Critically damped spring used to settle onto a snap target with carry-over velocity.
const SNAP_SPRING: Spring = Spring {
    response: 0.38,
    damping: 1.0,
};

/// Rubber-band resistance constant (matches standard asymptotic overscroll feel).
const RUBBER_BAND_COEFFICIENT: f32 = 0.55;

/// Time window over which pointer move samples contribute to release velocity (seconds).
const VELOCITY_WINDOW: f64 = 0.1;

/// If the pointer paused longer than this before lifting, release velocity is zero (seconds).
const PAUSE_CUTOFF: f64 = 0.06;

/// Minimum time span for velocity division to prevent single-event dt spikes (seconds).
const MIN_SPAN: f64 = 0.016;

/// Upper bound on estimated release velocity per axis (points per second).
const MAX_VELOCITY: f32 = 6000.0;

/// Applies smooth asymptotic rubber-band resistance when `offset` goes outside `min..=max`.
pub fn rubber_band(offset: f32, min: f32, max: f32, dimension: f32) -> f32 {
    if !min.is_finite() || !max.is_finite() {
        return 0.0;
    }

    let (min, max) = if min <= max { (min, max) } else { (max, min) };

    if !offset.is_finite() {
        return min;
    }

    if !dimension.is_finite() || dimension <= 0.0 {
        return offset.clamp(min, max);
    }

    if offset < min {
        let overshoot = min - offset;
        let damped =
            (1.0 - 1.0 / (overshoot * RUBBER_BAND_COEFFICIENT / dimension + 1.0)) * dimension;

        min - damped
    } else if offset > max {
        let overshoot = offset - max;
        let damped =
            (1.0 - 1.0 / (overshoot * RUBBER_BAND_COEFFICIENT / dimension + 1.0)) * dimension;

        max + damped
    } else {
        offset
    }
}

/// Inverse of [`rubber_band`], recovering the raw drag distance from a visually damped offset.
pub fn unrubber_band(visual: f32, min: f32, max: f32, dimension: f32) -> f32 {
    if !min.is_finite() || !max.is_finite() {
        return 0.0;
    }

    let (min, max) = if min <= max { (min, max) } else { (max, min) };

    if !visual.is_finite() {
        return min;
    }

    if !dimension.is_finite() || dimension <= 0.0 {
        return visual.clamp(min, max);
    }

    let invert = |damped: f32| {
        let ratio = (damped / dimension).clamp(0.0, 0.99);
        let raw = (dimension * ratio) / (RUBBER_BAND_COEFFICIENT * (1.0 - ratio));

        if raw.is_finite() { raw } else { damped }
    };

    if visual < min {
        min - invert(min - visual)
    } else if visual > max {
        max + invert(visual - max)
    } else {
        visual
    }
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    time: f64,
    dx: f32,
    dy: f32,
}

/// Estimates 2D pointer release velocity (points per second) from recent drag deltas.
#[derive(Debug, Default, Clone)]
pub struct VelocityTracker {
    samples: VecDeque<Sample>,
}

impl VelocityTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all recorded samples.
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// Records a drag delta `(dx, dy)` in content-scroll direction at `time` (seconds).
    pub fn push(&mut self, time: f64, dx: f32, dy: f32) {
        if !time.is_finite() || !dx.is_finite() || !dy.is_finite() {
            return;
        }

        // Non-monotonic timestamps reset the window cleanly.
        if self.samples.back().is_some_and(|last| time < last.time) {
            self.samples.clear();
        }

        self.samples.push_back(Sample { time, dx, dy });

        while self
            .samples
            .front()
            .is_some_and(|oldest| time - oldest.time > VELOCITY_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// Computes release velocity `(vx, vy)` in points per second at `now` (seconds).
    /// Returns `(0.0, 0.0)` if no recent motion occurred (finger paused before lifting).
    pub fn velocity(&self, now: f64) -> (f32, f32) {
        let (Some(first), Some(last)) = (self.samples.front(), self.samples.back()) else {
            return (0.0, 0.0);
        };

        if !now.is_finite() || now < last.time || now - last.time > PAUSE_CUTOFF {
            return (0.0, 0.0);
        }

        let mut total_x = 0.0f64;
        let mut total_y = 0.0f64;

        for sample in &self.samples {
            total_x += f64::from(sample.dx);
            total_y += f64::from(sample.dy);
        }

        let span = (now - first.time).max(MIN_SPAN);
        let vx = (total_x / span) as f32;
        let vy = (total_y / span) as f32;

        (
            if vx.is_finite() {
                vx.clamp(-MAX_VELOCITY, MAX_VELOCITY)
            } else {
                0.0
            },
            if vy.is_finite() {
                vy.clamp(-MAX_VELOCITY, MAX_VELOCITY)
            } else {
                0.0
            },
        )
    }
}

/// Active inertial / bounce motion along a single scroll axis.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    /// Exponential deceleration inside `0.0..=max`.
    Decay {
        start_pos: f64,
        start_vel: f64,
        start_time: f64,
        decay_rate: f64,
    },
    /// Critically damped spring returning to `target` (`0.0` or `max`) with carry-over velocity.
    Bounce {
        pos: f64,
        vel: f64,
        target: f64,
        last_time: f64,
    },
    /// Critically damped spring settling onto a snap `target` inside `0.0..=max`.
    Snap {
        pos: f64,
        vel: f64,
        target: f64,
        last_time: f64,
    },
}

/// 1D scroll momentum and rubber-band snap-back controller.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct ScrollMotion {
    phase: Option<Phase>,
    position: f64,
    velocity: f64,
}

impl ScrollMotion {
    pub const fn new() -> Self {
        Self {
            phase: None,
            position: 0.0,
            velocity: 0.0,
        }
    }

    /// Whether momentum coasting, snapping, or spring snap-back is still active.
    pub fn is_active(&self) -> bool {
        self.phase.is_some()
    }

    /// Whether the motion is currently springing back from overscroll past content bounds.
    pub fn is_bouncing(&self) -> bool {
        matches!(self.phase, Some(Phase::Bounce { .. }))
    }

    /// Whether the motion is currently settling onto a snap target.
    pub fn is_snapping(&self) -> bool {
        matches!(self.phase, Some(Phase::Snap { .. }))
    }

    /// The target position when bouncing or snapping, or `None` when coasting freely or idle.
    pub fn target(&self) -> Option<f32> {
        match self.phase {
            Some(Phase::Bounce { target, .. } | Phase::Snap { target, .. }) => Some(target as f32),
            Some(Phase::Decay { .. }) | None => None,
        }
    }

    /// Projects where natural exponential decay from `(pos, vel)` would come to rest within
    /// `0.0..=max`.
    pub fn projected_position(pos: f32, vel: f32, max: f32) -> f32 {
        if !pos.is_finite() || !max.is_finite() {
            return 0.0;
        }

        let pos = f64::from(pos);
        let vel = if vel.is_finite() { f64::from(vel) } else { 0.0 };
        let max = f64::from(max).max(0.0);

        if pos < 0.0 || pos > max || vel.abs() < STOP_VELOCITY {
            return pos.clamp(0.0, max) as f32;
        }

        let signed_stop = vel.signum() * STOP_VELOCITY;
        let distance = (vel - signed_stop) / DEFAULT_DECAY_RATE;

        (pos + distance).clamp(0.0, max) as f32
    }

    /// Current velocity in points per second (0 when idle).
    pub fn velocity(&self) -> f32 {
        self.velocity as f32
    }

    /// Stops any active motion immediately.
    pub fn stop(&mut self) {
        self.phase = None;
        self.velocity = 0.0;
    }

    /// Shifts all stored positions by `delta` (for lazy-list anchor shifts while coasting or bouncing).
    pub fn shift(&mut self, delta: f32) {
        if !delta.is_finite() || delta == 0.0 {
            return;
        }

        let delta = f64::from(delta);

        self.position += delta;

        match &mut self.phase {
            Some(Phase::Decay { start_pos, .. }) => *start_pos += delta,
            Some(Phase::Bounce { pos, target, .. } | Phase::Snap { pos, target, .. }) => {
                *pos += delta;
                *target += delta;
            }
            None => {}
        }
    }

    /// Begins a smooth critically damped spring from `pos` with carry-over velocity `vel` onto
    /// `target` (clamped to `0.0..=max`). When released outside bounds, enters the bounce phase.
    pub fn start_to(&mut self, pos: f32, vel: f32, target: f32, max: f32, now: f64) {
        let pos = if pos.is_finite() { f64::from(pos) } else { 0.0 };
        let vel = if vel.is_finite() { f64::from(vel) } else { 0.0 };
        let max = if max.is_finite() {
            f64::from(max).max(0.0)
        } else {
            0.0
        };
        let target = if target.is_finite() {
            f64::from(target).clamp(0.0, max)
        } else {
            pos.clamp(0.0, max)
        };

        self.position = pos;
        self.velocity = vel;

        if !now.is_finite() {
            self.phase = None;
            self.velocity = 0.0;

            return;
        }

        if pos < 0.0 || pos > max {
            let outward = (pos < 0.0 && vel < 0.0) || (pos > max && vel > 0.0);
            let start_vel = if outward { vel * 0.25 } else { vel };

            self.velocity = start_vel;
            self.phase = Some(Phase::Bounce {
                pos,
                vel: start_vel,
                target,
                last_time: now,
            });

            return;
        }

        if (pos - target).abs() < SETTLE_EPSILON && vel.abs() < SETTLE_VELOCITY {
            self.position = target;
            self.phase = None;
            self.velocity = 0.0;

            return;
        }

        self.phase = Some(Phase::Snap {
            pos,
            vel,
            target,
            last_time: now,
        });
    }

    /// Begins inertial coasting or boundary snap-back from `pos` with release velocity `vel`
    /// (points per second) at time `now` (seconds) within bounds `0.0..=max`.
    pub fn start(&mut self, pos: f32, vel: f32, max: f32, now: f64) {
        let pos = if pos.is_finite() { f64::from(pos) } else { 0.0 };
        let vel = if vel.is_finite() { f64::from(vel) } else { 0.0 };
        let max = if max.is_finite() {
            f64::from(max).max(0.0)
        } else {
            0.0
        };

        self.position = pos;
        self.velocity = vel;

        if !now.is_finite() {
            self.phase = None;
            self.velocity = 0.0;

            return;
        }

        // Released outside bounds: snap back immediately with carry-over velocity.
        if pos < 0.0 || pos > max {
            let target = pos.clamp(0.0, max);

            // Damp outward velocity so releasing while already stretched does not catapult far out.
            let outward = (pos < 0.0 && vel < 0.0) || (pos > max && vel > 0.0);
            let start_vel = if outward { vel * 0.25 } else { vel };

            self.velocity = start_vel;
            self.phase = Some(Phase::Bounce {
                pos,
                vel: start_vel,
                target,
                last_time: now,
            });

            return;
        }

        // At a boundary moving further out with no room: settle immediately (no jitter).
        if (pos <= 0.0 && vel <= 0.0) || (pos >= max && vel >= 0.0) {
            self.phase = None;
            self.velocity = 0.0;

            return;
        }

        if vel.abs() < STOP_VELOCITY {
            self.phase = None;
            self.velocity = 0.0;

            return;
        }

        self.phase = Some(Phase::Decay {
            start_pos: pos,
            start_vel: vel,
            start_time: now,
            decay_rate: DEFAULT_DECAY_RATE,
        });
    }

    /// Evaluates the motion at `now` (seconds) within current bounds `0.0..=max`, returning
    /// `Some(new_position)` while active (and on the final settling step), or `None` when idle.
    pub fn sample(&mut self, max: f32, now: f64) -> Option<f32> {
        let phase = self.phase?;
        let max = if max.is_finite() {
            f64::from(max).max(0.0)
        } else {
            0.0
        };

        if !now.is_finite() {
            self.stop();

            return Some((self.position.clamp(0.0, max)) as f32);
        }

        match phase {
            Phase::Decay {
                start_pos,
                start_vel,
                start_time,
                decay_rate,
            } => {
                let elapsed = (now - start_time).max(0.0);
                let factor = (-decay_rate * elapsed).exp();
                let pos = start_pos + (start_vel / decay_rate) * (1.0 - factor);
                let vel = start_vel * factor;

                // Crossed a boundary during this step: transition into spring bounce.
                if pos < 0.0 || pos > max {
                    let bound = if pos < 0.0 { 0.0 } else { max };

                    // If content shrank so `start_pos` is now outside `0..=max`, transition smoothly
                    // from the current decayed `(pos, vel)` rather than snapping to `bound`.
                    let (next_pos, next_vel) = if start_pos < 0.0 || start_pos > max {
                        let outward = (pos < 0.0 && vel < 0.0) || (pos > max && vel > 0.0);
                        let bounce_vel = if outward { vel * 0.25 } else { vel };

                        (pos, bounce_vel)
                    } else {
                        let ratio = 1.0 - decay_rate * (bound - start_pos) / start_vel;
                        let hit_elapsed = if ratio > 0.0 && ratio <= 1.0 {
                            -ratio.ln() / decay_rate
                        } else if ratio <= 0.0 {
                            elapsed
                        } else {
                            0.0
                        };
                        let hit_vel = start_vel * (-decay_rate * hit_elapsed).exp();
                        // Scale down boundary impact velocity so rubber-band bounce feels restrained.
                        let bounce_vel = hit_vel * 0.45;
                        let remain = (elapsed - hit_elapsed).max(0.0);

                        BOUNCE_SPRING.step(bound, bounce_vel, bound, remain)
                    };

                    self.position = next_pos;
                    self.velocity = next_vel;

                    if (next_pos - bound).abs() < SETTLE_EPSILON && next_vel.abs() < SETTLE_VELOCITY
                    {
                        self.position = bound;
                        self.stop();
                    } else {
                        self.phase = Some(Phase::Bounce {
                            pos: next_pos,
                            vel: next_vel,
                            target: bound,
                            last_time: now,
                        });
                    }

                    return Some(self.position as f32);
                }

                self.position = pos;
                self.velocity = vel;

                if vel.abs() < STOP_VELOCITY {
                    self.stop();
                }

                Some(self.position as f32)
            }
            Phase::Bounce {
                pos,
                vel,
                target,
                last_time,
            } => {
                let target = target.clamp(0.0, max);
                let dt = (now - last_time).max(0.0);
                let (next_pos, next_vel) = BOUNCE_SPRING.step(pos, vel, target, dt);

                self.position = next_pos;
                self.velocity = next_vel;

                if (next_pos - target).abs() < SETTLE_EPSILON && next_vel.abs() < SETTLE_VELOCITY {
                    self.position = target;
                    self.stop();
                } else {
                    self.phase = Some(Phase::Bounce {
                        pos: next_pos,
                        vel: next_vel,
                        target,
                        last_time: now.max(last_time),
                    });
                }

                Some(self.position as f32)
            }
            Phase::Snap {
                pos,
                vel,
                target,
                last_time,
            } => {
                let target = target.clamp(0.0, max);
                let dt = (now - last_time).max(0.0);
                let (next_pos, next_vel) = SNAP_SPRING.step(pos, vel, target, dt);

                self.position = next_pos;
                self.velocity = next_vel;

                if (next_pos - target).abs() < SETTLE_EPSILON && next_vel.abs() < SETTLE_VELOCITY {
                    self.position = target;
                    self.stop();
                } else {
                    self.phase = Some(Phase::Snap {
                        pos: next_pos,
                        vel: next_vel,
                        target,
                        last_time: now.max(last_time),
                    });
                }

                Some(self.position as f32)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rubber_band_is_identity_in_bounds_and_asymptotic_outside() {
        assert_eq!(rubber_band(50.0, 0.0, 100.0, 200.0), 50.0);

        let low = rubber_band(-100.0, 0.0, 100.0, 200.0);
        let lower = rubber_band(-1000.0, 0.0, 100.0, 200.0);

        assert!(low < 0.0 && low > -100.0);
        assert!(lower < low && lower > -200.0);

        let recovered = unrubber_band(low, 0.0, 100.0, 200.0);
        assert!((recovered - (-100.0)).abs() < 0.01);

        let high = rubber_band(200.0, 0.0, 100.0, 200.0);
        assert!(high > 100.0 && high < 200.0);
        assert!((unrubber_band(high, 0.0, 100.0, 200.0) - 200.0).abs() < 0.01);
    }

    #[test]
    fn velocity_tracker_estimates_speed_and_zeros_after_pause() {
        let mut tracker = VelocityTracker::new();

        tracker.push(1.00, 0.0, 10.0);
        tracker.push(1.02, 0.0, 10.0);
        tracker.push(1.04, 0.0, 10.0);

        let (vx, vy) = tracker.velocity(1.05);

        assert_eq!(vx, 0.0);
        assert!((vy - 600.0).abs() < 1.0, "expected ~600 pt/s, got {vy}");

        // Finger paused > 60ms before lifting: velocity must be zero.
        assert_eq!(tracker.velocity(1.20), (0.0, 0.0));
    }

    #[test]
    fn scroll_motion_decays_smoothly_and_settles() {
        let mut motion = ScrollMotion::new();

        motion.start(0.0, 1000.0, 1000.0, 0.0);
        assert!(motion.is_active());

        let mid = motion.sample(1000.0, 0.5).unwrap();
        assert!(mid > 200.0 && mid < 500.0);
        assert!(motion.is_active());

        let end = motion.sample(1000.0, 5.0).unwrap();
        assert!((end - 500.0).abs() < 1.0);
        assert!(!motion.is_active());
    }

    #[test]
    fn scroll_motion_bounces_off_boundary_and_returns_to_bound() {
        let mut motion = ScrollMotion::new();

        motion.start(90.0, 1200.0, 100.0, 0.0);

        let mut overshot = false;
        let mut t = 0.0;

        for _ in 0..180 {
            t += 1.0 / 60.0;

            if let Some(pos) = motion.sample(100.0, t) {
                if pos > 100.5 {
                    overshot = true;
                }
            } else {
                break;
            }
        }

        assert!(
            overshot,
            "fast flick into edge should rubber-band overshoot"
        );
        assert!(!motion.is_active(), "bounce should settle within 3s");
        assert!((motion.position - 100.0).abs() < 0.01);
    }

    #[test]
    fn scroll_motion_snaps_back_when_released_overscrolled() {
        let mut motion = ScrollMotion::new();

        motion.start(-40.0, 0.0, 200.0, 0.0);
        assert!(motion.is_active());

        let mut last = -40.0;
        let mut t = 0.0;

        for _ in 0..180 {
            t += 1.0 / 60.0;

            if let Some(pos) = motion.sample(200.0, t) {
                last = pos;
            } else {
                break;
            }
        }

        assert!(!motion.is_active());
        assert!(last.abs() < 0.01);
    }

    #[test]
    fn rubber_band_handles_inverted_or_non_finite_bounds_without_panicking() {
        assert_eq!(rubber_band(50.0, 100.0, 0.0, 200.0), 50.0);
        assert_eq!(unrubber_band(50.0, 100.0, 0.0, 200.0), 50.0);
        assert_eq!(rubber_band(50.0, f32::NAN, 100.0, 200.0), 0.0);
        assert_eq!(unrubber_band(50.0, 0.0, f32::INFINITY, 200.0), 0.0);
        assert!(unrubber_band(-100.0, 0.0, 100.0, f32::MAX).is_finite());
    }

    #[test]
    fn velocity_tracker_rejects_reversed_clock_and_motion_handles_shrinking_bounds_and_shift() {
        let mut tracker = VelocityTracker::new();

        tracker.push(2.0, 0.0, 20.0);
        tracker.push(2.02, 0.0, 20.0);
        assert_eq!(tracker.velocity(1.5), (0.0, 0.0));

        // Content shrinks past start_pos mid-decay -> transitions smoothly instead of snapping.
        let mut motion = ScrollMotion::new();
        motion.start(500.0, 400.0, 1000.0, 0.0);
        let shrunk = motion.sample(100.0, 0.05).unwrap();
        assert!(
            shrunk > 400.0,
            "shrinking bounds should transition smoothly from current position, got {shrunk}"
        );
        assert!(motion.is_active());

        // Shift moves active decay position cleanly.
        let mut shifted = ScrollMotion::new();
        shifted.start(100.0, 200.0, 1000.0, 0.0);
        shifted.shift(50.0);
        let after = shifted.sample(1000.0, 0.0).unwrap();
        assert!((after - 150.0).abs() < 0.01);
    }

    #[test]
    fn projected_position_matches_decay_and_start_to_settles_smoothly() {
        let projected = ScrollMotion::projected_position(0.0, 1000.0, 1000.0);
        assert!(
            (projected - 495.0).abs() < 1.0,
            "expected ~495pt, got {projected}"
        );
        assert_eq!(ScrollMotion::projected_position(50.0, 5.0, 1000.0), 50.0);
        assert_eq!(ScrollMotion::projected_position(-20.0, 0.0, 1000.0), 0.0);
        assert_eq!(
            ScrollMotion::projected_position(f32::NAN, 100.0, 1000.0),
            0.0
        );

        let mut motion = ScrollMotion::new();
        motion.start_to(120.0, 350.0, 200.0, 600.0, 0.0);
        assert!(motion.is_active());
        assert!(motion.is_snapping());
        assert!(!motion.is_bouncing());
        assert_eq!(motion.target(), Some(200.0));

        let mut t = 0.0;
        let mut last = 120.0;
        for _ in 0..180 {
            t += 1.0 / 60.0;
            if let Some(pos) = motion.sample(600.0, t) {
                last = pos;
            } else {
                break;
            }
        }

        assert!(!motion.is_active());
        assert!((last - 200.0).abs() < 0.01, "expected 200.0, got {last}");

        // Released overscrolled enters bouncing phase toward clamped target.
        motion.start_to(-30.0, 0.0, 0.0, 600.0, 0.0);
        assert!(motion.is_bouncing());
        assert!(!motion.is_snapping());

        // Shift moves both position and snap target.
        let mut shifted = ScrollMotion::new();
        shifted.start_to(100.0, 0.0, 200.0, 600.0, 0.0);
        shifted.shift(50.0);
        assert_eq!(shifted.target(), Some(250.0));
    }
}

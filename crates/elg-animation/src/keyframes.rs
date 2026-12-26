//! Keyframe animations: parallel property tracks made of sequential duration-based keyframes
//! (`Linear`, `Cubic`, `Spring`, and `Move`).

use crate::Interpolate;
use crate::spring::{PlaybackPosition, PlaybackSchedule, finite_duration};

pub use crate::spring::Spring;

/// One sequential segment inside a keyframe track.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyframeSegment<T> {
    /// Linearly interpolates to `target` over `duration` seconds.
    Linear { target: T, duration: f64 },
    /// Smoothly interpolates to `target` over `duration` seconds using a cubic spline through
    /// neighboring keyframes.
    Cubic { target: T, duration: f64 },
    /// Moves toward `target` over `duration` seconds using damped spring physics, carrying velocity
    /// from the previous segment.
    Spring {
        target: T,
        duration: f64,
        spring: Spring,
    },
    /// Jumps immediately to `target` with zero duration.
    Move { target: T },
}

impl<T> KeyframeSegment<T> {
    /// The duration of this segment in seconds (always finite and non-negative).
    pub fn duration(&self) -> f64 {
        match self {
            Self::Linear { duration, .. }
            | Self::Cubic { duration, .. }
            | Self::Spring { duration, .. } => finite_duration(*duration),
            Self::Move { .. } => 0.0,
        }
    }

    /// The target value at the end of this segment.
    pub fn target(&self) -> &T {
        match self {
            Self::Linear { target, .. }
            | Self::Cubic { target, .. }
            | Self::Spring { target, .. }
            | Self::Move { target } => target,
        }
    }
}

/// Which visual property of a view a [`PropertyTrack`] animates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyframeProperty {
    Opacity,
    OffsetX,
    OffsetY,
    Scale,
    ScaleX,
    ScaleY,
    Rotation,
    SkewX,
    SkewY,
    Blur,
}

impl KeyframeProperty {
    /// Neutral starting value when a track does not specify an explicit initial value.
    pub const fn neutral(self) -> f32 {
        match self {
            Self::Opacity | Self::Scale | Self::ScaleX | Self::ScaleY => 1.0,
            Self::OffsetX
            | Self::OffsetY
            | Self::Rotation
            | Self::SkewX
            | Self::SkewY
            | Self::Blur => 0.0,
        }
    }
}

/// A sequential keyframe track driving a single scalar [`KeyframeProperty`].
#[derive(Debug, Clone, PartialEq)]
pub struct PropertyTrack {
    pub property: KeyframeProperty,
    /// Optional explicit initial value at `t = 0`; defaults to `property.neutral()`.
    pub initial: Option<f32>,
    pub segments: Vec<KeyframeSegment<f32>>,
}

impl PropertyTrack {
    /// Creates an empty track for `property`.
    pub fn new(property: KeyframeProperty) -> Self {
        Self {
            property,
            initial: None,
            segments: Vec::new(),
        }
    }

    /// Sets an explicit starting value at `t = 0`.
    pub fn initial(mut self, value: f32) -> Self {
        self.initial = value.is_finite().then_some(value);

        self
    }

    /// Appends a segment to this track.
    pub fn push(mut self, segment: KeyframeSegment<f32>) -> Self {
        self.segments
            .push(sanitize_scalar_segment(segment, self.property.neutral()));

        self
    }

    /// Appends multiple segments to this track.
    pub fn extend(mut self, segments: impl IntoIterator<Item = KeyframeSegment<f32>>) -> Self {
        let neutral = self.property.neutral();

        self.segments.extend(
            segments
                .into_iter()
                .map(|seg| sanitize_scalar_segment(seg, neutral)),
        );

        self
    }

    /// Total duration of this track in seconds.
    pub fn duration(&self) -> f64 {
        self.segments.iter().map(KeyframeSegment::duration).sum()
    }

    /// Evaluates this track at `time` seconds (`0.0..=duration`).
    pub fn sample(&self, time: f64) -> f32 {
        let start = self.initial.unwrap_or_else(|| self.property.neutral());

        sample_scalar_segments(start, &self.segments, time)
    }
}

/// The combined visual values sampled from a [`KeyframeTimeline`] at a moment in time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyframeValues {
    pub opacity: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotation: f32,
    pub skew_x: f32,
    pub skew_y: f32,
    pub blur: f32,
}

impl Default for KeyframeValues {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation: 0.0,
            skew_x: 0.0,
            skew_y: 0.0,
            blur: 0.0,
        }
    }
}

impl KeyframeValues {
    /// Whether every property is at its neutral identity value.
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }
}

/// Playback configuration for a [`KeyframeTimeline`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyframePlayback {
    /// Delay in seconds before playback begins.
    pub delay: f64,
    /// Number of plays; negative repeats forever.
    pub plays: i32,
    /// When true, every second play runs backwards.
    pub autoreverses: bool,
}

impl Default for KeyframePlayback {
    fn default() -> Self {
        Self {
            delay: 0.0,
            plays: 1,
            autoreverses: false,
        }
    }
}

/// A collection of parallel [`PropertyTrack`]s that play together on one timeline.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyframeTimeline {
    tracks: Vec<PropertyTrack>,
}

impl KeyframeTimeline {
    /// Creates an empty timeline with no tracks.
    pub fn new() -> Self {
        Self { tracks: Vec::new() }
    }

    /// Adds a [`PropertyTrack`] to this timeline.
    pub fn track(mut self, track: PropertyTrack) -> Self {
        self.tracks.push(track);

        self
    }

    /// Adds multiple [`PropertyTrack`]s to this timeline.
    pub fn tracks(mut self, tracks: impl IntoIterator<Item = PropertyTrack>) -> Self {
        self.tracks.extend(tracks);

        self
    }

    /// The tracks in this timeline.
    pub fn all_tracks(&self) -> &[PropertyTrack] {
        &self.tracks
    }

    /// Whether the timeline has no tracks.
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// Total duration in seconds (the longest track's duration).
    pub fn duration(&self) -> f64 {
        self.tracks
            .iter()
            .map(PropertyTrack::duration)
            .fold(0.0, f64::max)
    }

    /// Evaluates every track at `time` seconds (`0.0..=duration`). Tracks shorter than `time` hold
    /// their final value while longer tracks finish.
    pub fn values(&self, time: f64) -> KeyframeValues {
        let mut out = KeyframeValues::default();

        for track in &self.tracks {
            let value = track.sample(time);

            match track.property {
                KeyframeProperty::Opacity => out.opacity = value,
                KeyframeProperty::OffsetX => out.offset_x = value,
                KeyframeProperty::OffsetY => out.offset_y = value,
                KeyframeProperty::Scale => {
                    out.scale_x *= value;
                    out.scale_y *= value;
                }
                KeyframeProperty::ScaleX => out.scale_x *= value,
                KeyframeProperty::ScaleY => out.scale_y *= value,
                KeyframeProperty::Rotation => out.rotation = value,
                KeyframeProperty::SkewX => out.skew_x = value,
                KeyframeProperty::SkewY => out.skew_y = value,
                KeyframeProperty::Blur => out.blur = value,
            }
        }

        out
    }

    /// Evaluates this timeline at `elapsed` seconds under `playback`, returning
    /// `(values, still_animating)`.
    pub fn sample_playback(
        &self,
        elapsed: f64,
        playback: KeyframePlayback,
    ) -> (KeyframeValues, bool) {
        let length = self.duration();

        if self.tracks.is_empty() || !elapsed.is_finite() {
            return (self.values(0.0), false);
        }

        let schedule = PlaybackSchedule {
            delay: finite_duration(playback.delay),
            plays: playback.plays,
            autoreverses: playback.autoreverses,
        };

        if length <= 0.0 && elapsed >= schedule.delay {
            return (self.values(0.0), playback.plays < 0);
        }

        match schedule.position(elapsed, length) {
            PlaybackPosition::BeforeStart => (self.values(0.0), true),
            PlaybackPosition::SinglePlay { t, finished } => (self.values(t.min(length)), !finished),
            PlaybackPosition::Cycle { local, reversed } => {
                let sample_time = if reversed {
                    (length - local).max(0.0)
                } else {
                    local
                };

                (self.values(sample_time), true)
            }
            PlaybackPosition::Finished { at_start } => {
                let end_time = if at_start { 0.0 } else { length };

                (self.values(end_time), false)
            }
        }
    }
}

/// A generic keyframe timeline over any [`Interpolate`] type (such as `Point`, `Color`, or
/// `Transform2D`), for `Canvas` or custom animations.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueTimeline<T> {
    initial: T,
    segments: Vec<KeyframeSegment<T>>,
}

impl<T: Interpolate> ValueTimeline<T> {
    /// Creates a timeline starting at `initial`.
    pub fn new(initial: T) -> Self {
        Self {
            initial,
            segments: Vec::new(),
        }
    }

    /// Appends a [`KeyframeSegment`].
    pub fn push(mut self, segment: KeyframeSegment<T>) -> Self {
        self.segments.push(segment);

        self
    }

    /// Appends a linear keyframe to `target` over `duration` seconds.
    pub fn linear(self, target: T, duration: f64) -> Self {
        self.push(KeyframeSegment::Linear {
            target,
            duration: finite_duration(duration),
        })
    }

    /// Appends a cubic-eased keyframe to `target` over `duration` seconds.
    pub fn cubic(self, target: T, duration: f64) -> Self {
        self.push(KeyframeSegment::Cubic {
            target,
            duration: finite_duration(duration),
        })
    }

    /// Appends a spring keyframe to `target` over `duration` seconds.
    pub fn spring(self, target: T, duration: f64, spring: Spring) -> Self {
        self.push(KeyframeSegment::Spring {
            target,
            duration: finite_duration(duration),
            spring,
        })
    }

    /// Appends an instant jump to `target`.
    pub fn jump(self, target: T) -> Self {
        self.push(KeyframeSegment::Move { target })
    }

    /// Starting value at `t = 0`.
    pub fn initial(&self) -> &T {
        &self.initial
    }

    /// Whether the timeline has no segments.
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// Total duration in seconds.
    pub fn duration(&self) -> f64 {
        self.segments.iter().map(KeyframeSegment::duration).sum()
    }

    /// Evaluates the timeline at `elapsed` seconds under `playback`, returning
    /// `(value, still_animating)`.
    pub fn sample_playback(&self, elapsed: f64, playback: KeyframePlayback) -> (T, bool) {
        let length = self.duration();

        if self.segments.is_empty() || !elapsed.is_finite() {
            return (self.value(0.0), false);
        }

        let schedule = PlaybackSchedule {
            delay: finite_duration(playback.delay),
            plays: playback.plays,
            autoreverses: playback.autoreverses,
        };

        if length <= 0.0 && elapsed >= schedule.delay {
            return (self.value(0.0), playback.plays < 0);
        }

        match schedule.position(elapsed, length) {
            PlaybackPosition::BeforeStart => (self.value(0.0), true),
            PlaybackPosition::SinglePlay { t, finished } => (self.value(t.min(length)), !finished),
            PlaybackPosition::Cycle { local, reversed } => {
                let sample_time = if reversed {
                    (length - local).max(0.0)
                } else {
                    local
                };

                (self.value(sample_time), true)
            }
            PlaybackPosition::Finished { at_start } => {
                let end_time = if at_start { 0.0 } else { length };

                (self.value(end_time), false)
            }
        }
    }

    /// Evaluates the timeline at `time` seconds.
    pub fn value(&self, time: f64) -> T {
        if self.segments.is_empty() || !time.is_finite() {
            return self.initial.clone();
        }

        let mut remaining = time.max(0.0);
        let mut from = self.initial.clone();

        for segment in &self.segments {
            let duration = segment.duration();

            if duration <= 0.0 {
                // Instant Move (or zero-duration segment) takes effect at or after its timestamp,
                // matching `PropertyTrack::sample`.
                from = segment.target().clone();
                continue;
            }

            if remaining < duration {
                let u = (remaining / duration).clamp(0.0, 1.0);
                let progress = match segment {
                    KeyframeSegment::Linear { .. } => u,
                    KeyframeSegment::Cubic { .. } => u * u * (3.0 - 2.0 * u),
                    KeyframeSegment::Spring { spring, .. } => spring.progress(remaining),
                    KeyframeSegment::Move { .. } => 1.0,
                };

                return from.interpolate(segment.target(), progress);
            }

            remaining -= duration;
            from = match segment {
                KeyframeSegment::Spring { spring, target, .. } => {
                    from.interpolate(target, spring.progress(duration))
                }
                _ => segment.target().clone(),
            };
        }

        from
    }
}

fn sanitize_scalar_segment(segment: KeyframeSegment<f32>, fallback: f32) -> KeyframeSegment<f32> {
    let finite = |v: f32| if v.is_finite() { v } else { fallback };

    match segment {
        KeyframeSegment::Linear { target, duration } => KeyframeSegment::Linear {
            target: finite(target),
            duration: finite_duration(duration),
        },
        KeyframeSegment::Cubic { target, duration } => KeyframeSegment::Cubic {
            target: finite(target),
            duration: finite_duration(duration),
        },
        KeyframeSegment::Spring {
            target,
            duration,
            spring,
        } => KeyframeSegment::Spring {
            target: finite(target),
            duration: finite_duration(duration),
            spring: Spring::new(spring.response, spring.damping),
        },
        KeyframeSegment::Move { target } => KeyframeSegment::Move {
            target: finite(target),
        },
    }
}

/// Evaluates scalar segments with continuous velocity across springs and Catmull-Rom cubic splines.
fn sample_scalar_segments(initial: f32, segments: &[KeyframeSegment<f32>], time: f64) -> f32 {
    if segments.is_empty() || !time.is_finite() {
        return initial;
    }

    let time = time.max(0.0);
    let mut pos = f64::from(initial);
    let mut vel = 0.0_f64;
    let mut elapsed = 0.0_f64;

    for (index, segment) in segments.iter().enumerate() {
        let duration = segment.duration();
        let target = f64::from(*segment.target());

        if duration <= 0.0 {
            // Instant Move (or zero-duration segment) takes effect at or after its timestamp.
            if time >= elapsed {
                pos = target;
                vel = 0.0;
            } else {
                return pos as f32;
            }

            continue;
        }

        let end = elapsed + duration;
        let inside = time < end;
        let dt = if inside { time - elapsed } else { duration };

        match segment {
            KeyframeSegment::Linear { .. } => {
                let slope = (target - pos) / duration;
                let value = pos + slope * dt;

                if inside {
                    return value as f32;
                }

                pos = target;
                vel = slope;
            }
            KeyframeSegment::Cubic { .. } => {
                let m0 = cubic_start_velocity(pos, vel, target, duration, index, segments);
                let m1 = cubic_end_velocity(pos, target, duration, index, segments);
                let u = (dt / duration).clamp(0.0, 1.0);
                let value = hermite(pos, target, m0 * duration, m1 * duration, u);

                if inside {
                    return value as f32;
                }

                pos = target;
                vel = m1;
            }
            KeyframeSegment::Spring { spring, .. } => {
                let (next_pos, next_vel) = spring.step(pos, vel, target, dt);

                if inside {
                    return next_pos as f32;
                }

                pos = next_pos;
                vel = next_vel;
            }
            KeyframeSegment::Move { .. } => unreachable!("handled above"),
        }

        elapsed = end;
    }

    pos as f32
}

/// Start tangent for a cubic segment: continues velocity from the prior segment, or uses 0 at the
/// beginning / after a Move.
fn cubic_start_velocity(
    pos: f64,
    prev_vel: f64,
    _target: f64,
    _duration: f64,
    index: usize,
    segments: &[KeyframeSegment<f32>],
) -> f64 {
    if index == 0 {
        return 0.0;
    }

    match &segments[index - 1] {
        KeyframeSegment::Move { .. } => 0.0,
        KeyframeSegment::Linear { .. }
        | KeyframeSegment::Cubic { .. }
        | KeyframeSegment::Spring { .. } => {
            let _ = pos;
            prev_vel
        }
    }
}

/// End tangent for a cubic segment: smooth Catmull-Rom tangent into the following cubic segment,
/// linear slope into a linear segment, or 0 at the end / before a Move.
fn cubic_end_velocity(
    start: f64,
    target: f64,
    duration: f64,
    index: usize,
    segments: &[KeyframeSegment<f32>],
) -> f64 {
    let Some(next) = segments.get(index + 1) else {
        return 0.0;
    };
    let next_dur = next.duration();
    let next_target = f64::from(*next.target());

    match next {
        KeyframeSegment::Cubic { .. } if next_dur > 0.0 => {
            // Centripetal-style time-weighted secant slope across the two adjacent segments.
            (next_target - start) / (duration + next_dur)
        }
        KeyframeSegment::Linear { .. } if next_dur > 0.0 => (next_target - target) / next_dur,
        KeyframeSegment::Spring { .. } => (target - start) / duration,
        _ => 0.0,
    }
}

fn hermite(p0: f64, p1: f64, t0: f64, t1: f64, u: f64) -> f64 {
    let u2 = u * u;
    let u3 = u2 * u;

    (2.0 * u3 - 3.0 * u2 + 1.0) * p0
        + (u3 - 2.0 * u2 + u) * t0
        + (-2.0 * u3 + 3.0 * u2) * p1
        + (u3 - u2) * t1
}

#[cfg(test)]
mod tests {
    use super::*;
    use elg_geometry::Point;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn linear_and_move_segments_sample_exact_values() {
        let track = PropertyTrack::new(KeyframeProperty::OffsetX)
            .push(KeyframeSegment::Linear {
                target: 100.0,
                duration: 1.0,
            })
            .push(KeyframeSegment::Move { target: 20.0 })
            .push(KeyframeSegment::Linear {
                target: 60.0,
                duration: 2.0,
            });

        assert_eq!(track.duration(), 3.0);
        assert!(near(track.sample(0.0), 0.0));
        assert!(near(track.sample(0.5), 50.0));
        assert!(near(track.sample(1.0), 20.0));
        assert!(near(track.sample(2.0), 40.0));
        assert!(near(track.sample(3.0), 60.0));
        assert!(near(track.sample(5.0), 60.0));
    }

    #[test]
    fn cubic_keyframes_pass_through_control_points_smoothly() {
        let track = PropertyTrack::new(KeyframeProperty::OffsetY)
            .push(KeyframeSegment::Cubic {
                target: -20.0,
                duration: 0.5,
            })
            .push(KeyframeSegment::Cubic {
                target: 20.0,
                duration: 0.5,
            })
            .push(KeyframeSegment::Cubic {
                target: 0.0,
                duration: 0.5,
            });

        assert!(near(track.sample(0.0), 0.0));
        assert!(near(track.sample(0.5), -20.0));
        assert!(near(track.sample(1.0), 20.0));
        assert!(near(track.sample(1.5), 0.0));

        // Velocity at the join (0.5) should be continuous (left and right finite differences match).
        let eps = 1e-4;
        let left_slope = (track.sample(0.5) - track.sample(0.5 - eps)) / eps as f32;
        let right_slope = (track.sample(0.5 + eps) - track.sample(0.5)) / eps as f32;

        assert!(
            (left_slope - right_slope).abs() < 0.25,
            "left={left_slope}, right={right_slope}"
        );
    }

    #[test]
    fn spring_keyframes_overshoot_when_bouncy_and_stay_finite_on_bad_inputs() {
        let bouncy = PropertyTrack::new(KeyframeProperty::Scale).push(KeyframeSegment::Spring {
            target: 2.0,
            duration: 1.0,
            spring: Spring::bouncy(),
        });
        let peak = (0..=100)
            .map(|i| bouncy.sample(f64::from(i) / 100.0))
            .fold(f32::MIN, f32::max);

        assert!(peak > 2.0, "bouncy spring should overshoot target: {peak}");
        assert!(near(bouncy.sample(0.0), 1.0));

        let bad = PropertyTrack::new(KeyframeProperty::Opacity).push(KeyframeSegment::Spring {
            target: f32::NAN,
            duration: f64::INFINITY,
            spring: Spring::new(f64::NAN, f64::INFINITY),
        });

        assert!(bad.sample(0.5).is_finite());
        assert!(bad.sample(f64::NAN).is_finite());
    }

    #[test]
    fn parallel_tracks_hold_shorter_tracks_while_longer_tracks_finish() {
        let timeline = KeyframeTimeline::new()
            .track(
                PropertyTrack::new(KeyframeProperty::Opacity).push(KeyframeSegment::Linear {
                    target: 0.5,
                    duration: 0.5,
                }),
            )
            .track(
                PropertyTrack::new(KeyframeProperty::Rotation).push(KeyframeSegment::Linear {
                    target: 180.0,
                    duration: 2.0,
                }),
            );

        assert_eq!(timeline.duration(), 2.0);

        let mid = timeline.values(1.0);

        assert!(near(mid.opacity, 0.5));
        assert!(near(mid.rotation, 90.0));
    }

    #[test]
    fn playback_handles_delay_repeating_and_autoreverse() {
        let timeline = KeyframeTimeline::new().track(
            PropertyTrack::new(KeyframeProperty::OffsetX).push(KeyframeSegment::Linear {
                target: 100.0,
                duration: 1.0,
            }),
        );
        let opts = KeyframePlayback {
            delay: 0.5,
            plays: 2,
            autoreverses: true,
        };

        let (before, anim) = timeline.sample_playback(0.2, opts);
        assert!(near(before.offset_x, 0.0) && anim);

        let (forward, anim) = timeline.sample_playback(1.0, opts);
        assert!(near(forward.offset_x, 50.0) && anim);

        let (reverse, anim) = timeline.sample_playback(2.0, opts);
        assert!(near(reverse.offset_x, 50.0) && anim);

        let (done, anim) = timeline.sample_playback(3.0, opts);
        assert!(near(done.offset_x, 0.0) && !anim);
    }

    #[test]
    fn generic_value_timeline_interpolates_points() {
        let path = ValueTimeline::new(Point::new(0.0, 0.0))
            .linear(Point::new(100.0, 0.0), 1.0)
            .cubic(Point::new(100.0, 50.0), 1.0);

        assert_eq!(path.duration(), 2.0);

        let p = path.value(0.5);
        assert!(near(p.x, 50.0) && near(p.y, 0.0));

        let p2 = path.value(1.5);
        assert!(near(p2.x, 100.0) && near(p2.y, 25.0));

        // A leading Move takes effect at t = 0, matching PropertyTrack::sample.
        let jumped = ValueTimeline::new(0.0_f32).jump(42.0).linear(100.0, 1.0);
        assert!(near(jumped.value(0.0), 42.0));
        assert!(near(jumped.value(0.5), 71.0));
    }

    #[test]
    fn value_timeline_sample_playback_supports_delay_repeating_and_autoreverse() {
        let wave = ValueTimeline::new(0.2_f32).linear(0.8, 1.0);
        let opts = KeyframePlayback {
            delay: 0.5,
            plays: 2,
            autoreverses: true,
        };

        let (before, anim) = wave.sample_playback(0.25, opts);
        assert!(near(before, 0.2) && anim);

        let (forward, anim) = wave.sample_playback(1.0, opts);
        assert!(near(forward, 0.5) && anim);

        let (reverse, anim) = wave.sample_playback(2.0, opts);
        assert!(near(reverse, 0.5) && anim);

        let (done, anim) = wave.sample_playback(3.0, opts);
        assert!(near(done, 0.2) && !anim);

        let forever = KeyframePlayback {
            delay: 0.0,
            plays: -1,
            autoreverses: false,
        };
        let (looped, anim) = wave.sample_playback(5.5, forever);
        assert!(near(looped, 0.5) && anim);
    }
}

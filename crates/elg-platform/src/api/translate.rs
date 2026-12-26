//! What is the same in how each platform turns what the user did into [`InputEvent`](crate::InputEvent)s:
//! how presses are counted as clicks, how far a notch of a wheel scrolls, and what a key press says.
//! They are choices of this port, where the C++ and the window systems leave something open.

// Without the window system and off the web nothing uses it, and its tests do.
#![cfg_attr(not(any(feature = "system", target_arch = "wasm32")), allow(dead_code))]

use crate::{GesturePhase, InputEvent, Key, Modifiers, PointerButton, PointerSource, WindowId};
use std::collections::HashMap;

/// Minimum separation in logical points between two contacts before computing
/// scale ratios or rotation angles.
const MIN_TWO_FINGER_DISTANCE: f32 = 1.0;

/// Change in inter-finger distance (in logical points) required to begin a pinch gesture.
const MAGNIFY_SLOP: f32 = 4.0;

/// Change in inter-finger angle (in degrees) required to begin a rotation gesture.
const ROTATE_SLOP_DEGREES: f32 = 3.0;

/// Minimum non-zero gesture delta emitted in a `Changed` step.
const GESTURE_DELTA_EPSILON: f32 = 1e-6;

/// How long after a press another press of the same button still counts toward the same click.
const CLICK_TIME: f64 = 0.5;

/// How far, in points, the pointer may be from the first press for that.
const CLICK_DISTANCE: f32 = 4.0;

/// How far, in points, a finger tap may be from the first tap to count as a multi-tap.
const TOUCH_CLICK_DISTANCE: f32 = 16.0;

/// How far a notch of a wheel scrolls, in points.
pub(crate) const POINTS_PER_NOTCH: f32 = 48.0;

/// The press that the next one may be the second of.
struct LastPress {
    window: WindowId,
    button: PointerButton,
    source: PointerSource,
    position: (f32, f32),
    time: f64,
    clicks: u32,
}

/// Counts presses as clicks: a press is the second of two when it comes soon after the one before it
/// and close to where that was, and a release says what its press said.
#[derive(Default)]
pub(crate) struct Clicks {
    last: Option<LastPress>,
    /// How many clicks each button that is held was pressed as, for its release to say.
    held: HashMap<(WindowId, PointerButton), u32>,
}

impl Clicks {
    /// A press of `button` at `position` (in points) at time `now` (in seconds): how many presses it
    /// is the last of.
    pub(crate) fn press(
        &mut self,
        window: WindowId,
        button: PointerButton,
        source: PointerSource,
        position: (f32, f32),
        now: f64,
    ) -> u32 {
        let slop = match source {
            PointerSource::Touch => TOUCH_CLICK_DISTANCE,
            PointerSource::Mouse | PointerSource::Pen => CLICK_DISTANCE,
        };
        let continues = self.last.as_ref().is_some_and(|last| {
            last.window == window
                && last.button == button
                && last.source == source
                && now - last.time <= CLICK_TIME
                && (last.position.0 - position.0).hypot(last.position.1 - position.1) <= slop
        });

        let clicks = match (&self.last, continues) {
            (Some(last), true) => last.clicks + 1,
            _ => 1,
        };

        self.last = Some(LastPress {
            window,
            button,
            source,
            position,
            time: now,
            clicks,
        });

        self.held.insert((window, button), clicks);

        clicks
    }

    /// A release of `button`: what its press said, or 1 for a release that has no press.
    pub(crate) fn release(&mut self, window: WindowId, button: PointerButton) -> u32 {
        self.held.remove(&(window, button)).unwrap_or(1)
    }

    /// A press was cancelled by the system: forget its held count and break any multi-click chain.
    pub(crate) fn cancel(&mut self, window: WindowId, button: PointerButton) {
        self.held.remove(&(window, button));

        if self
            .last
            .as_ref()
            .is_some_and(|p| p.window == window && p.button == button)
        {
            self.last = None;
        }
    }

    /// The window is gone: nothing is kept of it.
    pub(crate) fn forget(&mut self, window: WindowId) {
        self.held.retain(|(held_in, _), _| *held_in != window);

        if self.last.as_ref().is_some_and(|p| p.window == window) {
            self.last = None;
        }
    }
}

/// What a key press or release is told as: the key, and the text it made if text is being taken. A
/// key held with Control or the Super key makes no text, and nor does one that made control
/// characters.
pub(crate) fn key_events(
    pressed: bool,
    key: Key,
    repeat: bool,
    text: Option<&str>,
    text_input: bool,
    modifiers: Modifiers,
) -> Vec<InputEvent> {
    let mut events = vec![InputEvent::Key {
        pressed,
        key,
        modifiers,
        repeat,
    }];

    let makes_text = pressed
        && text_input
        && !modifiers.control
        && !modifiers.super_key
        && text.is_some_and(|t| !t.is_empty() && !t.chars().any(char::is_control));

    if makes_text && let Some(text) = text {
        events.push(InputEvent::TextCommit(text.to_owned()));
    }

    events
}

/// Wraps an angle difference in radians into `(-PI, PI]`.
fn wrap_radians(mut delta: f32) -> f32 {
    use std::f32::consts::{PI, TAU};

    if !delta.is_finite() {
        return 0.0;
    }

    while delta > PI {
        delta -= TAU;
    }

    while delta <= -PI {
        delta += TAU;
    }

    delta
}

/// Computes `(midpoint, distance, angle_radians)` from two contact points in logical points
/// (x right, y down, so increasing angle is clockwise).
fn pair_geometry(a: (f32, f32), b: (f32, f32)) -> ((f32, f32), f32, f32) {
    let midpoint = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let distance = dx.hypot(dy);
    let angle = dy.atan2(dx);

    (midpoint, distance, angle)
}

#[derive(Debug, Clone, Copy)]
struct TwoFingerBaseline {
    initial_distance: f32,
    initial_angle: f32,
    last_distance: f32,
    last_angle: f32,
}

#[derive(Debug, Clone, Copy)]
struct TwoFingerState {
    /// Ordered contact pair kept stable while both contacts remain down.
    ids: (u64, u64),
    baseline: Option<TwoFingerBaseline>,
    midpoint: (f32, f32),
    magnify_active: bool,
    rotate_active: bool,
}

impl TwoFingerState {
    fn new(ids: (u64, u64), a: (f32, f32), b: (f32, f32)) -> Self {
        let (midpoint, distance, angle) = pair_geometry(a, b);
        let baseline = (distance.is_finite() && distance >= MIN_TWO_FINGER_DISTANCE).then_some(
            TwoFingerBaseline {
                initial_distance: distance,
                initial_angle: angle,
                last_distance: distance,
                last_angle: angle,
            },
        );

        Self {
            ids,
            baseline,
            midpoint,
            magnify_active: false,
            rotate_active: false,
        }
    }
}

/// Tracks active touch contacts on one window, routing single-finger touches to pointer events
/// and synthesizing [`InputEvent::Magnify`] and [`InputEvent::Rotate`] from 2-finger gestures.
#[derive(Default)]
pub(crate) struct TouchTracker {
    primary: Option<u64>,
    last_primary_pos: (f32, f32),
    touches: HashMap<u64, (f32, f32)>,
    two_finger: Option<TwoFingerState>,
}

impl TouchTracker {
    /// Whether any touch contact is currently active on this window.
    pub(crate) fn has_active_touches(&self) -> bool {
        self.primary.is_some() || !self.touches.is_empty()
    }

    /// Last known position of the primary contact or the active 2-finger midpoint, if any.
    pub(crate) fn last_position(&self) -> Option<(f32, f32)> {
        if let Some(state) = self.two_finger {
            return Some(state.midpoint);
        }

        if self.primary.is_some() {
            return Some(self.last_primary_pos);
        }

        None
    }

    /// Handles a touch contact going down.
    pub(crate) fn started(
        &mut self,
        window: WindowId,
        id: u64,
        position: (f32, f32),
        modifiers: Modifiers,
        now: f64,
        clicks: &mut Clicks,
    ) -> Vec<InputEvent> {
        self.touches.insert(id, position);

        let mut events = Vec::new();

        match self.touches.len() {
            1 => {
                if self.primary.is_none() {
                    self.primary = Some(id);
                    self.last_primary_pos = position;

                    let count = clicks.press(
                        window,
                        PointerButton::Left,
                        PointerSource::Touch,
                        position,
                        now,
                    );

                    events.push(InputEvent::PointerButton {
                        pressed: true,
                        position,
                        button: PointerButton::Left,
                        clicks: count,
                        modifiers,
                        source: PointerSource::Touch,
                    });
                }
            }
            2 => {
                self.init_two_finger();
            }
            _ => {
                // A third finger ends any active 2-finger pinch or rotate gesture cleanly.
                self.finish_two_finger(GesturePhase::Ended, &mut events);
            }
        }

        events
    }

    /// Handles a touch contact moving.
    pub(crate) fn moved(
        &mut self,
        window: WindowId,
        id: u64,
        position: (f32, f32),
        modifiers: Modifiers,
        clicks: &mut Clicks,
    ) -> Vec<InputEvent> {
        let Some(slot) = self.touches.get_mut(&id) else {
            return Vec::new();
        };

        *slot = position;

        if self.touches.len() == 2 {
            return self.update_two_finger(window, clicks);
        }

        if self.touches.len() == 1 && self.primary == Some(id) {
            self.last_primary_pos = position;

            return vec![InputEvent::PointerMoved {
                position,
                modifiers,
                source: PointerSource::Touch,
            }];
        }

        Vec::new()
    }

    /// Handles a touch contact lifting cleanly.
    pub(crate) fn ended(
        &mut self,
        window: WindowId,
        id: u64,
        position: (f32, f32),
        modifiers: Modifiers,
        clicks: &mut Clicks,
    ) -> Vec<InputEvent> {
        self.touches.remove(&id);

        let mut events = Vec::new();

        self.finish_two_finger(GesturePhase::Ended, &mut events);

        if self.touches.len() == 2 {
            self.init_two_finger();
        }

        if self.primary == Some(id) {
            self.primary = None;
            self.last_primary_pos = position;

            let count = clicks.release(window, PointerButton::Left);

            events.push(InputEvent::PointerButton {
                pressed: false,
                position,
                button: PointerButton::Left,
                clicks: count,
                modifiers,
                source: PointerSource::Touch,
            });
        }

        events
    }

    /// Handles a single touch contact being cancelled by the system.
    pub(crate) fn cancelled(
        &mut self,
        window: WindowId,
        id: u64,
        position: (f32, f32),
        fallback_position: (f32, f32),
        clicks: &mut Clicks,
    ) -> Vec<InputEvent> {
        let last = self.touches.remove(&id);

        let mut events = Vec::new();

        self.finish_two_finger(GesturePhase::Cancelled, &mut events);

        if self.touches.len() == 2 {
            self.init_two_finger();
        }

        if self.primary == Some(id) {
            self.primary = None;

            // Capture-loss cancellations may carry (0, 0); prefer the last known touch position.
            let position = if position == (0.0, 0.0) {
                last.unwrap_or(fallback_position)
            } else {
                position
            };

            clicks.cancel(window, PointerButton::Left);
            events.push(InputEvent::PointerCancel {
                position,
                button: PointerButton::Left,
                source: PointerSource::Touch,
            });
        }

        events
    }

    /// Cancels all active touches and any active 2-finger gesture (e.g. on focus loss or blur).
    pub(crate) fn cancel_all(
        &mut self,
        window: WindowId,
        fallback_position: (f32, f32),
        clicks: &mut Clicks,
    ) -> Vec<InputEvent> {
        let mut events = Vec::new();

        self.finish_two_finger(GesturePhase::Cancelled, &mut events);

        if let Some(id) = self.primary.take() {
            let position =
                self.touches
                    .remove(&id)
                    .unwrap_or(if self.last_primary_pos != (0.0, 0.0) {
                        self.last_primary_pos
                    } else {
                        fallback_position
                    });

            clicks.cancel(window, PointerButton::Left);
            events.push(InputEvent::PointerCancel {
                position,
                button: PointerButton::Left,
                source: PointerSource::Touch,
            });
        }

        self.touches.clear();

        events
    }

    fn init_two_finger(&mut self) {
        let mut ids: Vec<u64> = self.touches.keys().copied().collect();

        if ids.len() != 2 {
            self.two_finger = None;

            return;
        }

        ids.sort_unstable();

        // Keep the primary contact first when present so the pair order is stable.
        let ordered = if self.primary == Some(ids[1]) {
            (ids[1], ids[0])
        } else {
            (ids[0], ids[1])
        };
        let a = self.touches[&ordered.0];
        let b = self.touches[&ordered.1];

        self.two_finger = Some(TwoFingerState::new(ordered, a, b));
    }

    fn cancel_primary_for_gesture(
        &mut self,
        window: WindowId,
        clicks: &mut Clicks,
        events: &mut Vec<InputEvent>,
    ) {
        let Some(id) = self.primary.take() else {
            return;
        };

        let position = self
            .touches
            .get(&id)
            .copied()
            .unwrap_or(self.last_primary_pos);

        clicks.cancel(window, PointerButton::Left);
        events.push(InputEvent::PointerCancel {
            position,
            button: PointerButton::Left,
            source: PointerSource::Touch,
        });
    }

    fn update_two_finger(&mut self, window: WindowId, clicks: &mut Clicks) -> Vec<InputEvent> {
        if self.two_finger.is_none() {
            self.init_two_finger();
        }

        let Some(mut state) = self.two_finger else {
            return Vec::new();
        };
        let (Some(&a), Some(&b)) = (
            self.touches.get(&state.ids.0),
            self.touches.get(&state.ids.1),
        ) else {
            self.two_finger = None;

            return Vec::new();
        };

        let (midpoint, distance, angle) = pair_geometry(a, b);
        state.midpoint = midpoint;

        if !distance.is_finite() || distance < MIN_TWO_FINGER_DISTANCE {
            self.two_finger = Some(state);

            return Vec::new();
        }

        let Some(mut base) = state.baseline else {
            state.baseline = Some(TwoFingerBaseline {
                initial_distance: distance,
                initial_angle: angle,
                last_distance: distance,
                last_angle: angle,
            });
            self.two_finger = Some(state);

            return Vec::new();
        };

        let mut events = Vec::new();

        if !state.magnify_active && (distance - base.initial_distance).abs() >= MAGNIFY_SLOP {
            self.cancel_primary_for_gesture(window, clicks, &mut events);
            state.magnify_active = true;
            events.push(InputEvent::Magnify {
                position: midpoint,
                amount: 0.0,
                phase: GesturePhase::Began,
            });
        }

        if state.magnify_active {
            let amount = (distance / base.last_distance) - 1.0;

            if amount.is_finite() && amount.abs() > GESTURE_DELTA_EPSILON {
                base.last_distance = distance;
                events.push(InputEvent::Magnify {
                    position: midpoint,
                    amount,
                    phase: GesturePhase::Changed,
                });
            }
        }

        let total_turn = wrap_radians(angle - base.initial_angle).to_degrees();

        if !state.rotate_active && total_turn.abs() >= ROTATE_SLOP_DEGREES {
            self.cancel_primary_for_gesture(window, clicks, &mut events);
            state.rotate_active = true;
            events.push(InputEvent::Rotate {
                position: midpoint,
                degrees: 0.0,
                phase: GesturePhase::Began,
            });
        }

        if state.rotate_active {
            let degrees = wrap_radians(angle - base.last_angle).to_degrees();

            if degrees.is_finite() && degrees.abs() > GESTURE_DELTA_EPSILON {
                base.last_angle = angle;
                events.push(InputEvent::Rotate {
                    position: midpoint,
                    degrees,
                    phase: GesturePhase::Changed,
                });
            }
        }

        state.baseline = Some(base);
        self.two_finger = Some(state);

        events
    }

    fn finish_two_finger(&mut self, phase: GesturePhase, events: &mut Vec<InputEvent>) {
        let Some(state) = self.two_finger.take() else {
            return;
        };

        if state.magnify_active {
            events.push(InputEvent::Magnify {
                position: state.midpoint,
                amount: 0.0,
                phase,
            });
        }

        if state.rotate_active {
            events.push(InputEvent::Rotate {
                position: state.midpoint,
                degrees: 0.0,
                phase,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: PointerButton = PointerButton::Left;
    const MOUSE: PointerSource = PointerSource::Mouse;
    const TOUCH: PointerSource = PointerSource::Touch;
    const WINDOW: WindowId = WindowId(1);

    #[test]
    fn presses_close_together_in_time_and_place_count_up_and_a_release_says_what_its_press_did() {
        let mut clicks = Clicks::default();

        assert_eq!(clicks.press(WINDOW, LEFT, MOUSE, (10.0, 10.0), 0.0), 1);
        assert_eq!(clicks.release(WINDOW, LEFT), 1);
        assert_eq!(clicks.press(WINDOW, LEFT, MOUSE, (12.0, 10.0), 0.3), 2);
        assert_eq!(clicks.release(WINDOW, LEFT), 2);
        assert_eq!(clicks.press(WINDOW, LEFT, MOUSE, (12.0, 10.0), 0.6), 3);

        // Too late, too far, another button, another source or another window start again.
        assert_eq!(clicks.press(WINDOW, LEFT, MOUSE, (12.0, 10.0), 1.2), 1);
        assert_eq!(clicks.press(WINDOW, LEFT, MOUSE, (40.0, 10.0), 1.3), 1);
        assert_eq!(
            clicks.press(WINDOW, PointerButton::Right, MOUSE, (40.0, 10.0), 1.4),
            1
        );
        assert_eq!(
            clicks.press(WindowId(2), PointerButton::Right, MOUSE, (40.0, 10.0), 1.5),
            1
        );

        // Touch allows wider slop (up to 16pt) and does not chain with mouse clicks.
        assert_eq!(clicks.press(WINDOW, LEFT, TOUCH, (10.0, 10.0), 2.0), 1);
        assert_eq!(clicks.press(WINDOW, LEFT, TOUCH, (22.0, 10.0), 2.2), 2);
        clicks.cancel(WINDOW, LEFT);
        assert_eq!(clicks.press(WINDOW, LEFT, TOUCH, (22.0, 10.0), 2.3), 1);

        // A release that has no press says one.
        assert_eq!(clicks.release(WindowId(3), LEFT), 1);
    }

    #[test]
    fn a_window_that_is_forgotten_starts_its_clicks_again() {
        let mut clicks = Clicks::default();

        clicks.press(WINDOW, LEFT, MOUSE, (1.0, 1.0), 0.0);
        clicks.forget(WINDOW);

        assert_eq!(clicks.press(WINDOW, LEFT, MOUSE, (1.0, 1.0), 0.1), 1);
        assert_eq!(clicks.release(WINDOW, LEFT), 1);
    }

    #[test]
    fn a_key_makes_text_only_when_text_is_taken_and_no_command_key_is_held() {
        let text = |input, modifiers| {
            key_events(true, Key::Letter('A'), false, Some("a"), input, modifiers)
        };
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };

        assert_eq!(text(false, Modifiers::default()).len(), 1);
        assert_eq!(text(true, Modifiers::default()).len(), 2);
        assert_eq!(text(true, ctrl).len(), 1);
        assert_eq!(
            key_events(
                true,
                Key::Enter,
                false,
                Some("\r"),
                true,
                Modifiers::default()
            )
            .len(),
            1,
            "a control character is no text"
        );
        assert_eq!(
            key_events(
                false,
                Key::Letter('A'),
                false,
                Some("a"),
                true,
                Modifiers::default()
            )
            .len(),
            1,
            "a release makes none"
        );
    }
}

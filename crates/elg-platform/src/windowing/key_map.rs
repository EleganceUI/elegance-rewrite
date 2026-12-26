//! Turns what winit says the user did into [`InputEvent`]s.
//!
//! Where the C++ or winit leave something open, these are choices of this port: a click is counted
//! as the second of two when it comes within `CLICK_TIME` of the press before it and
//! `CLICK_DISTANCE` points of where that was; a notch of a wheel is `POINTS_PER_NOTCH` points (all
//! three are in `crate::translate`, which the web platform shares); and what winit gives no time for
//! is timed when it is translated.

use crate::translate::{Clicks, POINTS_PER_NOTCH, TouchTracker};
use crate::{
    DropEvent, GesturePhase, InputEvent, Key, Modifiers, PointerButton, PointerSource, WindowId,
};
use std::collections::HashMap;
use winit::event::{
    ElementState, Ime, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent,
};
use winit::keyboard::{Key as WinitKey, KeyLocation, ModifiersState, NamedKey};

/// What is kept of one window between its events.
#[derive(Default)]
struct PerWindow {
    position: (f32, f32),
    /// Whether a scroll gesture has begun and not ended.
    scrolling: bool,
    /// Whether files are being dragged over it, as the window system has told.
    hovering: bool,
    /// Whether files were dropped on it that the end of the drop has not been told of.
    dropped: bool,
    /// Active touch contacts and 2-finger pinch/rotate gesture synthesis.
    touches: TouchTracker,
}

/// Turns events, remembering what the next ones need: the modifiers, where the pointer is, and the
/// press that came before.
#[derive(Default)]
pub(crate) struct Translator {
    modifiers: Modifiers,
    windows: HashMap<WindowId, PerWindow>,
    clicks: Clicks,
}

/// A number that goes on to be rounded or compared: non-finite values fall back to 0.
fn finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn modifiers_of(state: ModifiersState) -> Modifiers {
    Modifiers {
        shift: state.shift_key(),
        control: state.control_key(),
        alt: state.alt_key(),
        super_key: state.super_key(),
    }
}

/// The step of a gesture that has no steps of its own to keep.
fn gesture_phase(phase: TouchPhase) -> GesturePhase {
    match phase {
        TouchPhase::Started => GesturePhase::Began,
        TouchPhase::Moved => GesturePhase::Changed,
        TouchPhase::Ended => GesturePhase::Ended,
        TouchPhase::Cancelled => GesturePhase::Cancelled,
    }
}

fn button_of(button: MouseButton) -> PointerButton {
    match button {
        MouseButton::Left => PointerButton::Left,
        MouseButton::Middle => PointerButton::Middle,
        MouseButton::Right => PointerButton::Right,
        _ => PointerButton::Other,
    }
}

/// Whether a key event of the window system is told to the window at all. A press that the window system made up
/// (`made_up`: winit's `is_synthetic`, on Windows and X11) is not: it is made for each key that is held when the window
/// gets the keyboard, and the key was pressed in another window, or before the window was there. Told as a press, a key
/// held while one window opens another would be pressed again in each that the keyboard goes to (F12, held while the
/// inspector opened, closed it and opened it again until the key came up). A release that it made up is told: the
/// window that loses the keyboard does not keep a key down that it saw go down.
pub(crate) fn key_is_told(pressed: bool, made_up: bool) -> bool {
    !(pressed && made_up)
}

/// The key by what it means, which winit gives without the modifiers.
pub(crate) fn key_of(key: &WinitKey, location: KeyLocation) -> Key {
    match key {
        WinitKey::Named(named) => match named {
            NamedKey::Enter => Key::Enter,
            NamedKey::Escape => Key::Escape,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Tab => Key::Tab,
            NamedKey::Space => Key::Space,
            NamedKey::Delete => Key::Delete,
            NamedKey::Insert => Key::Insert,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::ContextMenu => Key::Menu,
            NamedKey::F1 => Key::Function(1),
            NamedKey::F2 => Key::Function(2),
            NamedKey::F3 => Key::Function(3),
            NamedKey::F4 => Key::Function(4),
            NamedKey::F5 => Key::Function(5),
            NamedKey::F6 => Key::Function(6),
            NamedKey::F7 => Key::Function(7),
            NamedKey::F8 => Key::Function(8),
            NamedKey::F9 => Key::Function(9),
            NamedKey::F10 => Key::Function(10),
            NamedKey::F11 => Key::Function(11),
            NamedKey::F12 => Key::Function(12),
            _ => Key::Unknown,
        },
        // The keys of the keypad, but its Enter, are not those of the letters and the row of digits.
        WinitKey::Character(_) if location == KeyLocation::Numpad => Key::Unknown,
        WinitKey::Character(text) => {
            let mut chars = text.chars();

            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphabetic() => Key::Letter(c.to_ascii_uppercase()),
                (Some(c), None) if c.is_ascii_digit() => Key::Digit(c as u8 - b'0'),
                (Some(' '), None) => Key::Space,
                (Some(c), None) if c.is_ascii_punctuation() => Key::Symbol(c),
                _ => Key::Unknown,
            }
        }
        _ => Key::Unknown,
    }
}

impl Translator {
    /// The windows that files were dropped on since this was last asked, which the end of the drop
    /// is told of, in the order they were first dropped on.
    pub(crate) fn finish_drops(&mut self) -> Vec<WindowId> {
        let mut done: Vec<WindowId> = self
            .windows
            .iter_mut()
            .filter_map(|(window, known)| std::mem::take(&mut known.dropped).then_some(*window))
            .collect();

        done.sort();

        done
    }

    /// What the window's event is told as, if it is the user's. `scale` is the pixels to a point of
    /// the window and `now` the time in seconds. Keys are told by `key_events`.
    pub(crate) fn translate(
        &mut self,
        window: WindowId,
        scale: f64,
        event: &WindowEvent,
        now: f64,
    ) -> Vec<InputEvent> {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };

        match event {
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers_of(modifiers.state());

                Vec::new()
            }
            WindowEvent::CursorMoved { position, .. } => {
                let state = self.windows.entry(window).or_default();

                // While any touch is active, ignore synthetic cursor moves emitted alongside it (e.g. X11).
                if state.touches.has_active_touches() {
                    return Vec::new();
                }

                let position = (
                    finite((position.x / scale) as f32),
                    finite((position.y / scale) as f32),
                );

                state.position = position;

                vec![InputEvent::PointerMoved {
                    position,
                    modifiers: self.modifiers,
                    source: PointerSource::Mouse,
                }]
            }
            WindowEvent::Touch(touch) => self.touch(window, scale, touch, now),
            WindowEvent::Focused(false) => {
                let state = self.windows.entry(window).or_default();

                state
                    .touches
                    .cancel_all(window, state.position, &mut self.clicks)
            }
            WindowEvent::CursorLeft { .. } => vec![InputEvent::PointerLeft],
            WindowEvent::HoveredFile(path) => {
                let known = self.windows.entry(window).or_default();
                let mut events = Vec::new();

                if !std::mem::replace(&mut known.hovering, true) {
                    events.push(InputEvent::Drop(DropEvent::Begin));
                }

                // The window system tells no place for the files, but the pointer is where it was.
                events.push(InputEvent::Drop(DropEvent::Position(known.position)));
                events.push(InputEvent::Drop(DropEvent::File(path.clone())));

                events
            }
            WindowEvent::HoveredFileCancelled => {
                let known = self.windows.entry(window).or_default();

                if std::mem::take(&mut known.hovering) {
                    vec![InputEvent::Drop(DropEvent::Cancelled)]
                } else {
                    Vec::new()
                }
            }
            WindowEvent::DroppedFile(path) => {
                let known = self.windows.entry(window).or_default();
                let mut events = Vec::new();

                // The files that were dragged over are told again, one at a time, as they are
                // dropped: what was carried is carried anew.
                if !std::mem::replace(&mut known.dropped, true) {
                    events.push(InputEvent::Drop(DropEvent::Begin));
                    events.push(InputEvent::Drop(DropEvent::Position(known.position)));
                }

                known.hovering = false;
                events.push(InputEvent::Drop(DropEvent::File(path.clone())));

                events
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = *state == ElementState::Pressed;

                self.button(window, pressed, button_of(*button), now)
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                self.scroll(window, scale, delta, *phase, now)
            }
            WindowEvent::PinchGesture { delta, phase, .. } => {
                let position = self.windows.entry(window).or_default().position;

                vec![InputEvent::Magnify {
                    position,
                    amount: finite(*delta as f32),
                    phase: gesture_phase(*phase),
                }]
            }
            WindowEvent::RotationGesture { delta, phase, .. } => {
                let position = self.windows.entry(window).or_default().position;

                // winit turns counterclockwise.
                vec![InputEvent::Rotate {
                    position,
                    degrees: finite(-*delta),
                    phase: gesture_phase(*phase),
                }]
            }
            WindowEvent::Ime(Ime::Preedit(text, cursor)) => {
                // Where the cursor is, aligned to a UTF-8 boundary, or the end when the system says nowhere.
                let cursor = cursor.map_or(text.len(), |(start, _)| {
                    text.floor_char_boundary(start.min(text.len()))
                });

                vec![InputEvent::TextComposition {
                    text: text.clone(),
                    cursor,
                }]
            }
            WindowEvent::Ime(Ime::Commit(text)) => vec![InputEvent::TextCommit(text.clone())],
            // The input method is off, so what it was composing is given up.
            WindowEvent::Ime(Ime::Disabled) => vec![InputEvent::TextComposition {
                text: String::new(),
                cursor: 0,
            }],
            _ => Vec::new(),
        }
    }

    /// A press or a release of a button, with how many presses it is the last of.
    fn button(
        &mut self,
        window: WindowId,
        pressed: bool,
        button: PointerButton,
        now: f64,
    ) -> Vec<InputEvent> {
        let position = self.windows.entry(window).or_default().position;

        let clicks = if pressed {
            self.clicks
                .press(window, button, PointerSource::Mouse, position, now)
        } else {
            self.clicks.release(window, button)
        };

        vec![InputEvent::PointerButton {
            pressed,
            position,
            button,
            clicks,
            modifiers: self.modifiers,
            source: PointerSource::Mouse,
        }]
    }

    fn touch(&mut self, window: WindowId, scale: f64, touch: &Touch, now: f64) -> Vec<InputEvent> {
        let position = (
            finite((touch.location.x / scale) as f32),
            finite((touch.location.y / scale) as f32),
        );
        let state = self.windows.entry(window).or_default();
        let events = match touch.phase {
            TouchPhase::Started => state.touches.started(
                window,
                touch.id,
                position,
                self.modifiers,
                now,
                &mut self.clicks,
            ),
            TouchPhase::Moved => {
                state
                    .touches
                    .moved(window, touch.id, position, self.modifiers, &mut self.clicks)
            }
            TouchPhase::Ended => {
                state
                    .touches
                    .ended(window, touch.id, position, self.modifiers, &mut self.clicks)
            }
            TouchPhase::Cancelled => state.touches.cancelled(
                window,
                touch.id,
                position,
                state.position,
                &mut self.clicks,
            ),
        };

        if let Some(last) = state.touches.last_position() {
            state.position = last;
        } else if matches!(touch.phase, TouchPhase::Ended) {
            state.position = position;
        }

        events
    }

    fn scroll(
        &mut self,
        window: WindowId,
        scale: f64,
        delta: &MouseScrollDelta,
        phase: TouchPhase,
        now: f64,
    ) -> Vec<InputEvent> {
        // winit says how far the content is to move, which is the opposite of how far the view goes
        // toward the end of it.
        let (dx, dy, precise) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (
                -x * POINTS_PER_NOTCH,
                -y * POINTS_PER_NOTCH,
                x.fract() != 0.0 || y.fract() != 0.0,
            ),
            MouseScrollDelta::PixelDelta(pixels) => {
                (-(pixels.x / scale) as f32, -(pixels.y / scale) as f32, true)
            }
        };

        let state = self.windows.entry(window).or_default();

        // A wheel gives only moves, which are no steps of a gesture; one that began is told so.
        let phase = match phase {
            TouchPhase::Started => {
                state.scrolling = true;

                GesturePhase::Began
            }
            TouchPhase::Moved if state.scrolling => GesturePhase::Changed,
            TouchPhase::Moved => GesturePhase::None,
            TouchPhase::Ended => {
                state.scrolling = false;

                GesturePhase::Ended
            }
            TouchPhase::Cancelled => {
                state.scrolling = false;

                GesturePhase::Cancelled
            }
        };

        vec![InputEvent::Scroll {
            position: state.position,
            dx: finite(dx),
            dy: finite(dy),
            precise,
            phase,
            momentum: false,
            time: now,
            modifiers: self.modifiers,
        }]
    }

    /// The window is gone: nothing is kept of it.
    pub(crate) fn forget(&mut self, window: WindowId) {
        self.windows.remove(&window);
        self.clicks.forget(window);
    }

    pub(crate) fn modifiers(&self) -> Modifiers {
        self.modifiers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_that_the_window_system_made_up_is_not_told_and_a_release_it_made_up_is() {
        // Real presses and releases are told.
        assert!(key_is_told(true, false));
        assert!(key_is_told(false, false));

        // A key held as the window got the keyboard was not pressed in it.
        assert!(!key_is_told(true, true));
        // One that was let go of as it lost the keyboard is up.
        assert!(key_is_told(false, true));
    }
    use crate::translate::key_events;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, Modifiers as WinitModifiers};

    const WINDOW: WindowId = WindowId(1);

    fn moved(x: f64, y: f64) -> WindowEvent {
        WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(x, y),
        }
    }

    fn pressed(button: MouseButton) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button,
        }
    }

    fn released(button: MouseButton) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Released,
            button,
        }
    }

    fn wheel(delta: MouseScrollDelta, phase: TouchPhase) -> WindowEvent {
        WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta,
            phase,
        }
    }

    fn one(translator: &mut Translator, scale: f64, event: &WindowEvent, now: f64) -> InputEvent {
        let mut events = translator.translate(WINDOW, scale, event, now);

        assert_eq!(events.len(), 1, "{events:?}");

        events.remove(0)
    }

    fn clicks(event: InputEvent) -> u32 {
        match event {
            InputEvent::PointerButton { clicks, .. } => clicks,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_pointer_is_told_in_points_and_not_a_number_is_zero() {
        let mut t = Translator::default();

        assert_eq!(
            one(&mut t, 2.0, &moved(30.0, 11.0), 0.0),
            InputEvent::PointerMoved {
                position: (15.0, 5.5),
                modifiers: Modifiers::default(),
                source: PointerSource::Mouse,
            }
        );

        let InputEvent::PointerMoved { position, .. } =
            one(&mut t, 1.0, &moved(f64::NAN, 3.0), 0.0)
        else {
            panic!("a move")
        };

        assert_eq!(position, (0.0, 3.0));
        assert_eq!(
            one(
                &mut t,
                1.0,
                &WindowEvent::CursorLeft {
                    device_id: DeviceId::dummy()
                },
                0.0
            ),
            InputEvent::PointerLeft
        );
    }

    #[test]
    fn buttons_say_where_the_pointer_is_and_which_modifiers_are_held() {
        let mut t = Translator::default();

        assert!(
            t.translate(
                WINDOW,
                1.0,
                &WindowEvent::ModifiersChanged(WinitModifiers::from(
                    ModifiersState::SHIFT | ModifiersState::SUPER
                )),
                0.0
            )
            .is_empty()
        );

        t.translate(WINDOW, 1.0, &moved(8.0, 9.0), 0.0);

        assert_eq!(
            one(&mut t, 1.0, &pressed(MouseButton::Right), 1.0),
            InputEvent::PointerButton {
                pressed: true,
                position: (8.0, 9.0),
                button: PointerButton::Right,
                clicks: 1,
                modifiers: Modifiers {
                    shift: true,
                    control: false,
                    alt: false,
                    super_key: true
                },
                source: PointerSource::Mouse,
            }
        );

        let InputEvent::PointerButton { button, .. } =
            one(&mut t, 1.0, &pressed(MouseButton::Back), 5.0)
        else {
            panic!("a button")
        };

        assert_eq!(button, PointerButton::Other);
    }

    #[test]
    fn presses_close_together_in_time_and_place_count_up_and_a_release_says_what_its_press_did() {
        let mut t = Translator::default();

        t.translate(WINDOW, 1.0, &moved(10.0, 10.0), 0.0);

        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Left), 1.0)),
            1
        );
        assert_eq!(
            clicks(one(&mut t, 1.0, &released(MouseButton::Left), 1.05)),
            1
        );
        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Left), 1.3)),
            2
        );
        assert_eq!(
            clicks(one(&mut t, 1.0, &released(MouseButton::Left), 1.35)),
            2
        );
        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Left), 1.6)),
            3
        );

        // Too late, another button, and too far each start again.
        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Left), 2.2)),
            1
        );
        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Right), 2.3)),
            1
        );

        t.translate(WINDOW, 1.0, &moved(30.0, 10.0), 2.4);

        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Right), 2.4)),
            1
        );

        // Within reach, a little off.
        t.translate(WINDOW, 1.0, &moved(32.0, 11.0), 2.5);

        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Right), 2.5)),
            2
        );

        // A release says what its own press said, whatever was pressed in between.
        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Left), 20.0)),
            1
        );
        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Left), 20.1)),
            2
        );
        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Right), 20.2)),
            1
        );
        assert_eq!(
            clicks(one(&mut t, 1.0, &released(MouseButton::Left), 20.3)),
            2
        );
        assert_eq!(
            clicks(one(&mut t, 1.0, &released(MouseButton::Right), 20.4)),
            1
        );
    }

    #[test]
    fn a_wheel_scrolls_toward_the_end_of_the_content_by_notches_and_a_touch_pad_by_points() {
        let mut t = Translator::default();

        t.translate(WINDOW, 1.0, &moved(4.0, 6.0), 0.0);

        // Winit says how far the content moves: up a notch moves it down.
        let up = wheel(MouseScrollDelta::LineDelta(0.0, 1.0), TouchPhase::Moved);

        assert_eq!(
            one(&mut t, 1.0, &up, 3.0),
            InputEvent::Scroll {
                position: (4.0, 6.0),
                dx: 0.0,
                dy: -POINTS_PER_NOTCH,
                precise: false,
                phase: GesturePhase::None,
                momentum: false,
                time: 3.0,
                modifiers: Modifiers::default(),
            }
        );

        let InputEvent::Scroll {
            dx, dy, precise, ..
        } = one(
            &mut t,
            1.0,
            &wheel(MouseScrollDelta::LineDelta(-0.5, 0.0), TouchPhase::Moved),
            0.0,
        )
        else {
            panic!("a scroll")
        };

        // To the right is toward the end, and a fraction of a notch is a fine distance.
        assert_eq!((dx, dy, precise), (24.0, 0.0, true));

        let InputEvent::Scroll {
            dx, dy, precise, ..
        } = one(
            &mut t,
            2.0,
            &wheel(
                MouseScrollDelta::PixelDelta(PhysicalPosition::new(10.0, -30.0)),
                TouchPhase::Moved,
            ),
            0.0,
        )
        else {
            panic!("a scroll")
        };

        assert_eq!((dx, dy, precise), (-5.0, 15.0, true));
    }

    #[test]
    fn a_scroll_gesture_has_phases_only_between_its_beginning_and_its_end() {
        let mut t = Translator::default();
        let delta = MouseScrollDelta::PixelDelta(PhysicalPosition::new(1.0, 1.0));

        let phase_of = |t: &mut Translator, phase| {
            let InputEvent::Scroll { phase, .. } = one(t, 1.0, &wheel(delta, phase), 0.0) else {
                panic!("a scroll")
            };

            phase
        };

        assert_eq!(phase_of(&mut t, TouchPhase::Moved), GesturePhase::None);
        assert_eq!(phase_of(&mut t, TouchPhase::Started), GesturePhase::Began);
        assert_eq!(phase_of(&mut t, TouchPhase::Moved), GesturePhase::Changed);
        assert_eq!(phase_of(&mut t, TouchPhase::Ended), GesturePhase::Ended);
        assert_eq!(phase_of(&mut t, TouchPhase::Moved), GesturePhase::None);
        assert_eq!(phase_of(&mut t, TouchPhase::Started), GesturePhase::Began);
        assert_eq!(
            phase_of(&mut t, TouchPhase::Cancelled),
            GesturePhase::Cancelled
        );
        assert_eq!(phase_of(&mut t, TouchPhase::Moved), GesturePhase::None);
    }

    #[test]
    fn a_pinch_and_a_twist_are_told_where_the_pointer_is_and_the_twist_turns_clockwise() {
        let mut t = Translator::default();

        t.translate(WINDOW, 1.0, &moved(2.0, 3.0), 0.0);

        let pinch = WindowEvent::PinchGesture {
            device_id: DeviceId::dummy(),
            delta: -0.25,
            phase: TouchPhase::Moved,
        };
        let twist = WindowEvent::RotationGesture {
            device_id: DeviceId::dummy(),
            delta: 15.0,
            phase: TouchPhase::Started,
        };

        assert_eq!(
            one(&mut t, 1.0, &pinch, 0.0),
            InputEvent::Magnify {
                position: (2.0, 3.0),
                amount: -0.25,
                phase: GesturePhase::Changed
            }
        );
        assert_eq!(
            one(&mut t, 1.0, &twist, 0.0),
            InputEvent::Rotate {
                position: (2.0, 3.0),
                degrees: -15.0,
                phase: GesturePhase::Began
            }
        );
    }

    #[test]
    fn composition_and_commit_are_told_with_the_cursor_in_bytes() {
        let mut t = Translator::default();

        let composing = WindowEvent::Ime(Ime::Preedit("añ".into(), Some((1, 1))));

        assert_eq!(
            one(&mut t, 1.0, &composing, 0.0),
            InputEvent::TextComposition {
                text: "añ".into(),
                cursor: 1
            }
        );

        // No cursor is the end; one past the end is the end.
        let nowhere = WindowEvent::Ime(Ime::Preedit("añ".into(), None));
        let past = WindowEvent::Ime(Ime::Preedit("añ".into(), Some((99, 99))));

        for event in [nowhere, past] {
            assert_eq!(
                one(&mut t, 1.0, &event, 0.0),
                InputEvent::TextComposition {
                    text: "añ".into(),
                    cursor: 3
                }
            );
        }

        assert_eq!(
            one(&mut t, 1.0, &WindowEvent::Ime(Ime::Commit("ñ".into())), 0.0),
            InputEvent::TextCommit("ñ".into())
        );

        assert!(
            t.translate(WINDOW, 1.0, &WindowEvent::Ime(Ime::Enabled), 0.0)
                .is_empty()
        );

        // Switched off, what was being composed ends.
        assert_eq!(
            one(&mut t, 1.0, &WindowEvent::Ime(Ime::Disabled), 0.0),
            InputEvent::TextComposition {
                text: String::new(),
                cursor: 0
            }
        );
    }

    #[test]
    fn a_window_that_is_forgotten_starts_its_clicks_again() {
        let mut t = Translator::default();

        t.translate(WINDOW, 1.0, &moved(1.0, 1.0), 0.0);
        one(&mut t, 1.0, &pressed(MouseButton::Left), 1.0);

        t.forget(WINDOW);
        t.translate(WINDOW, 1.0, &moved(1.0, 1.0), 1.1);

        assert_eq!(
            clicks(one(&mut t, 1.0, &pressed(MouseButton::Left), 1.2)),
            1
        );
    }

    fn character(text: &str) -> WinitKey {
        WinitKey::Character(text.into())
    }

    #[test]
    fn keys_are_told_by_meaning_and_those_of_the_keypad_but_enter_are_unknown() {
        let standard = KeyLocation::Standard;

        assert_eq!(key_of(&character("a"), standard), Key::Letter('A'));
        assert_eq!(key_of(&character("A"), standard), Key::Letter('A'));
        assert_eq!(key_of(&character("7"), standard), Key::Digit(7));
        assert_eq!(key_of(&character(" "), standard), Key::Space);
        // The key of a French keyboard; Shift+1 comes as the 1 that it is without Shift.
        assert_eq!(key_of(&character("!"), standard), Key::Symbol('!'));

        for symbol in "`-=[]\\;',./".chars() {
            assert_eq!(
                key_of(&character(&symbol.to_string()), standard),
                Key::Symbol(symbol)
            );
        }

        assert_eq!(key_of(&character("\u{f6}"), standard), Key::Unknown);
        assert_eq!(key_of(&character("/"), KeyLocation::Numpad), Key::Unknown);
        assert_eq!(key_of(&character("ab"), standard), Key::Unknown);
        assert_eq!(key_of(&character("я"), standard), Key::Unknown);
        assert_eq!(key_of(&character("7"), KeyLocation::Numpad), Key::Unknown);
        assert_eq!(
            key_of(&WinitKey::Named(NamedKey::Enter), KeyLocation::Numpad),
            Key::Enter
        );
        assert_eq!(
            key_of(&WinitKey::Named(NamedKey::F12), standard),
            Key::Function(12)
        );
        assert_eq!(
            key_of(&WinitKey::Named(NamedKey::ContextMenu), standard),
            Key::Menu
        );
        assert_eq!(
            key_of(&WinitKey::Named(NamedKey::Shift), standard),
            Key::Unknown
        );
        assert_eq!(
            key_of(&WinitKey::Named(NamedKey::F13), standard),
            Key::Unknown
        );
    }

    #[test]
    fn a_key_makes_text_only_when_text_input_is_on_and_no_command_key_is_held() {
        let none = Modifiers::default();
        let control = Modifiers {
            control: true,
            ..none
        };
        let shift = Modifiers {
            shift: true,
            ..none
        };

        let key = |text, input, modifiers, pressed| {
            key_events(pressed, Key::Letter('A'), false, text, input, modifiers)
        };

        assert_eq!(key(Some("a"), false, none, true).len(), 1);
        assert_eq!(key(Some("a"), true, control, true).len(), 1);
        assert_eq!(key(Some("a"), true, none, false).len(), 1);
        assert_eq!(key(Some("\u{1}"), true, none, true).len(), 1);
        assert_eq!(key(Some(""), true, none, true).len(), 1);
        assert_eq!(key(None, true, none, true).len(), 1);

        let events = key(Some("A"), true, shift, true);

        assert_eq!(events.len(), 2);
        assert_eq!(events[1], InputEvent::TextCommit("A".into()));
        assert_eq!(
            events[0],
            InputEvent::Key {
                pressed: true,
                key: Key::Letter('A'),
                modifiers: shift,
                repeat: false
            }
        );
    }

    fn all(t: &mut Translator, event: &WindowEvent) -> Vec<InputEvent> {
        t.translate(WINDOW, 1.0, event, 0.0)
    }

    fn dropped_file(name: &str) -> WindowEvent {
        WindowEvent::DroppedFile(name.into())
    }

    #[test]
    fn files_dragged_over_begin_a_drag_once_and_carry_each_file_and_where_the_pointer_was() {
        let mut t = Translator::default();

        all(&mut t, &moved(20.0, 30.0));

        let first = all(&mut t, &WindowEvent::HoveredFile("a.txt".into()));

        assert_eq!(
            first,
            [
                InputEvent::Drop(DropEvent::Begin),
                InputEvent::Drop(DropEvent::Position((20.0, 30.0))),
                InputEvent::Drop(DropEvent::File("a.txt".into())),
            ]
        );

        // The second file of the same drag does not begin it again.
        let second = all(&mut t, &WindowEvent::HoveredFile("b.txt".into()));

        assert_eq!(second.len(), 2);
        assert_eq!(second[1], InputEvent::Drop(DropEvent::File("b.txt".into())));

        assert_eq!(
            all(&mut t, &WindowEvent::HoveredFileCancelled),
            [InputEvent::Drop(DropEvent::Cancelled)]
        );
        // Nothing to give up when nothing was over.
        assert!(all(&mut t, &WindowEvent::HoveredFileCancelled).is_empty());
    }

    #[test]
    fn a_drop_is_told_anew_file_by_file_and_its_end_once_for_all_of_them() {
        let mut t = Translator::default();

        all(&mut t, &WindowEvent::HoveredFile("a.txt".into()));

        let first = all(&mut t, &dropped_file("a.txt"));
        let second = all(&mut t, &dropped_file("b.txt"));

        assert_eq!(first[0], InputEvent::Drop(DropEvent::Begin));
        assert_eq!(first.len(), 3);
        assert_eq!(second, [InputEvent::Drop(DropEvent::File("b.txt".into()))]);

        assert_eq!(t.finish_drops(), [WINDOW]);
        assert!(t.finish_drops().is_empty());

        // What was dragged is not given up when it was dropped.
        assert!(all(&mut t, &WindowEvent::HoveredFileCancelled).is_empty());
    }

    fn touch_event(id: u64, phase: TouchPhase, x: f64, y: f64) -> WindowEvent {
        WindowEvent::Touch(Touch {
            device_id: DeviceId::dummy(),
            phase,
            location: PhysicalPosition::new(x, y),
            force: None,
            id,
        })
    }

    #[test]
    fn touch_events_translate_to_touch_pointer_events_and_isolate_small_secondary_contacts() {
        let mut t = Translator::default();

        // Primary finger down at scale 2.0 -> (20, 40) logical points.
        assert_eq!(
            one(
                &mut t,
                2.0,
                &touch_event(1, TouchPhase::Started, 40.0, 80.0),
                0.0
            ),
            InputEvent::PointerButton {
                pressed: true,
                position: (20.0, 40.0),
                button: PointerButton::Left,
                clicks: 1,
                modifiers: Modifiers::default(),
                source: PointerSource::Touch,
            }
        );

        // Synthetic cursor moves while primary touch is active are ignored (X11).
        assert!(
            t.translate(WINDOW, 2.0, &moved(40.0, 80.0), 0.01)
                .is_empty()
        );

        // Brief secondary finger tap within gesture slop does not cancel or corrupt primary touch.
        assert!(
            t.translate(
                WINDOW,
                2.0,
                &touch_event(2, TouchPhase::Started, 200.0, 200.0),
                0.02
            )
            .is_empty()
        );
        assert!(
            t.translate(
                WINDOW,
                2.0,
                &touch_event(2, TouchPhase::Moved, 202.0, 202.0),
                0.03
            )
            .is_empty()
        );
        assert!(
            t.translate(
                WINDOW,
                2.0,
                &touch_event(2, TouchPhase::Ended, 202.0, 202.0),
                0.035
            )
            .is_empty()
        );

        // Primary finger moves and lifts cleanly once it is the sole contact again.
        assert_eq!(
            one(
                &mut t,
                2.0,
                &touch_event(1, TouchPhase::Moved, 40.0, 120.0),
                0.04
            ),
            InputEvent::PointerMoved {
                position: (20.0, 60.0),
                modifiers: Modifiers::default(),
                source: PointerSource::Touch,
            }
        );
        assert_eq!(
            one(
                &mut t,
                2.0,
                &touch_event(1, TouchPhase::Ended, 40.0, 120.0),
                0.05
            ),
            InputEvent::PointerButton {
                pressed: false,
                position: (20.0, 60.0),
                button: PointerButton::Left,
                clicks: 1,
                modifiers: Modifiers::default(),
                source: PointerSource::Touch,
            }
        );
    }

    #[test]
    fn two_finger_pinch_synthesizes_magnify_events_and_cancels_primary_touch() {
        let mut t = Translator::default();

        // Two fingers down horizontally at (100, 100) and (200, 100) -> distance 100, midpoint (150, 100).
        one(
            &mut t,
            1.0,
            &touch_event(1, TouchPhase::Started, 100.0, 100.0),
            0.0,
        );
        assert!(
            t.translate(
                WINDOW,
                1.0,
                &touch_event(2, TouchPhase::Started, 200.0, 100.0),
                0.01
            )
            .is_empty()
        );

        // Move within deadzone (2pt spread) produces nothing.
        assert!(
            t.translate(
                WINDOW,
                1.0,
                &touch_event(2, TouchPhase::Moved, 202.0, 100.0),
                0.02
            )
            .is_empty()
        );

        // Spread finger 2 to (250, 100) -> distance 150 (1.5x), midpoint (175, 100).
        let spread = t.translate(
            WINDOW,
            1.0,
            &touch_event(2, TouchPhase::Moved, 250.0, 100.0),
            0.03,
        );
        assert_eq!(spread.len(), 3, "{spread:?}");
        assert_eq!(
            spread[0],
            InputEvent::PointerCancel {
                position: (100.0, 100.0),
                button: PointerButton::Left,
                source: PointerSource::Touch,
            }
        );
        assert_eq!(
            spread[1],
            InputEvent::Magnify {
                position: (175.0, 100.0),
                amount: 0.0,
                phase: GesturePhase::Began,
            }
        );
        let InputEvent::Magnify {
            position,
            amount,
            phase,
        } = spread[2]
        else {
            panic!("expected magnify changed: {spread:?}");
        };
        assert_eq!(position, (175.0, 100.0));
        assert_eq!(phase, GesturePhase::Changed);
        assert!((amount - 0.5).abs() < 1e-4, "amount={amount}");

        // Pinch back to distance 75 (0.5x of 150 -> amount -0.5), midpoint (137.5, 100).
        let pinch = one(
            &mut t,
            1.0,
            &touch_event(2, TouchPhase::Moved, 175.0, 100.0),
            0.04,
        );
        let InputEvent::Magnify {
            position,
            amount,
            phase,
        } = pinch
        else {
            panic!("expected magnify changed: {pinch:?}");
        };
        assert_eq!(position, (137.5, 100.0));
        assert_eq!(phase, GesturePhase::Changed);
        assert!((amount - (-0.5)).abs() < 1e-4, "amount={amount}");

        // Lifting either finger ends the gesture without emitting a stray button release.
        assert_eq!(
            one(
                &mut t,
                1.0,
                &touch_event(1, TouchPhase::Ended, 100.0, 100.0),
                0.05
            ),
            InputEvent::Magnify {
                position: (137.5, 100.0),
                amount: 0.0,
                phase: GesturePhase::Ended,
            }
        );
        assert!(
            t.translate(
                WINDOW,
                1.0,
                &touch_event(2, TouchPhase::Ended, 175.0, 100.0),
                0.06
            )
            .is_empty()
        );
    }

    #[test]
    fn two_finger_twist_synthesizes_clockwise_rotate_across_wrap_boundary() {
        let mut t = Translator::default();

        // Anchor finger 1 at (100, 100), finger 2 at (200, 100) (angle 0, radius 100).
        t.translate(
            WINDOW,
            1.0,
            &touch_event(1, TouchPhase::Started, 100.0, 100.0),
            0.0,
        );
        t.translate(
            WINDOW,
            1.0,
            &touch_event(2, TouchPhase::Started, 200.0, 100.0),
            0.01,
        );

        // Rotate 90 degrees clockwise in y-down space: finger 2 moves to (100, 200).
        let turn1 = t.translate(
            WINDOW,
            1.0,
            &touch_event(2, TouchPhase::Moved, 100.0, 200.0),
            0.02,
        );
        assert_eq!(turn1.len(), 3, "{turn1:?}");
        assert!(matches!(turn1[0], InputEvent::PointerCancel { .. }));
        assert_eq!(
            turn1[1],
            InputEvent::Rotate {
                position: (100.0, 150.0),
                degrees: 0.0,
                phase: GesturePhase::Began,
            }
        );
        let InputEvent::Rotate { degrees, phase, .. } = turn1[2] else {
            panic!("expected rotate changed: {turn1:?}");
        };
        assert_eq!(phase, GesturePhase::Changed);
        assert!((degrees - 90.0).abs() < 1e-3, "degrees={degrees}");

        // Continue 90 deg clockwise to (0, 100) (angle +PI), then 90 deg more to (100, 0) (angle -PI/2).
        let InputEvent::Rotate { degrees: d2, .. } = one(
            &mut t,
            1.0,
            &touch_event(2, TouchPhase::Moved, 0.0, 100.0),
            0.03,
        ) else {
            panic!("expected rotate changed");
        };
        assert!((d2 - 90.0).abs() < 1e-3, "d2={d2}");

        let InputEvent::Rotate { degrees: d3, .. } = one(
            &mut t,
            1.0,
            &touch_event(2, TouchPhase::Moved, 100.0, 0.0),
            0.04,
        ) else {
            panic!("expected rotate changed");
        };
        assert!((d3 - 90.0).abs() < 1e-3, "d3={d3}");

        // Lifting finger 2 ends the rotation cleanly.
        assert_eq!(
            one(
                &mut t,
                1.0,
                &touch_event(2, TouchPhase::Ended, 100.0, 0.0),
                0.05
            ),
            InputEvent::Rotate {
                position: (100.0, 50.0),
                degrees: 0.0,
                phase: GesturePhase::Ended,
            }
        );
    }

    #[test]
    fn third_finger_ends_active_gesture_and_cancel_or_focus_loss_cancels_it() {
        let mut t = Translator::default();

        // Start a pinch and verify a 3rd finger ends it cleanly.
        t.translate(
            WINDOW,
            1.0,
            &touch_event(1, TouchPhase::Started, 0.0, 0.0),
            0.0,
        );
        t.translate(
            WINDOW,
            1.0,
            &touch_event(2, TouchPhase::Started, 100.0, 0.0),
            0.01,
        );
        t.translate(
            WINDOW,
            1.0,
            &touch_event(2, TouchPhase::Moved, 150.0, 0.0),
            0.02,
        );

        assert_eq!(
            one(
                &mut t,
                1.0,
                &touch_event(3, TouchPhase::Started, 50.0, 50.0),
                0.03
            ),
            InputEvent::Magnify {
                position: (75.0, 0.0),
                amount: 0.0,
                phase: GesturePhase::Ended,
            }
        );

        // Lift finger 3 so 2 contacts remain, pinch again, then cancel via TouchPhase::Cancelled.
        assert!(
            t.translate(
                WINDOW,
                1.0,
                &touch_event(3, TouchPhase::Ended, 50.0, 50.0),
                0.04
            )
            .is_empty()
        );
        let resumed = t.translate(
            WINDOW,
            1.0,
            &touch_event(2, TouchPhase::Moved, 200.0, 0.0),
            0.05,
        );
        assert_eq!(resumed.len(), 2, "{resumed:?}");
        assert!(matches!(
            resumed[0],
            InputEvent::Magnify {
                phase: GesturePhase::Began,
                ..
            }
        ));
        assert_eq!(
            one(
                &mut t,
                1.0,
                &touch_event(2, TouchPhase::Cancelled, 0.0, 0.0),
                0.06
            ),
            InputEvent::Magnify {
                position: (100.0, 0.0),
                amount: 0.0,
                phase: GesturePhase::Cancelled,
            }
        );
        t.translate(
            WINDOW,
            1.0,
            &touch_event(1, TouchPhase::Ended, 0.0, 0.0),
            0.07,
        );

        // Start a pinch and verify Focused(false) cancels it cleanly.
        t.translate(
            WINDOW,
            1.0,
            &touch_event(10, TouchPhase::Started, 0.0, 0.0),
            1.0,
        );
        t.translate(
            WINDOW,
            1.0,
            &touch_event(11, TouchPhase::Started, 100.0, 0.0),
            1.01,
        );
        t.translate(
            WINDOW,
            1.0,
            &touch_event(11, TouchPhase::Moved, 160.0, 0.0),
            1.02,
        );
        assert_eq!(
            one(&mut t, 1.0, &WindowEvent::Focused(false), 1.03),
            InputEvent::Magnify {
                position: (80.0, 0.0),
                amount: 0.0,
                phase: GesturePhase::Cancelled,
            }
        );
    }

    #[test]
    fn coincident_two_finger_contacts_never_emit_non_finite_values() {
        let mut t = Translator::default();

        t.translate(
            WINDOW,
            1.0,
            &touch_event(1, TouchPhase::Started, 50.0, 50.0),
            0.0,
        );
        t.translate(
            WINDOW,
            1.0,
            &touch_event(2, TouchPhase::Started, 50.0, 50.0),
            0.01,
        );

        // First separation establishes the baseline without dividing by zero.
        assert!(
            t.translate(
                WINDOW,
                1.0,
                &touch_event(2, TouchPhase::Moved, 100.0, 50.0),
                0.02
            )
            .is_empty()
        );

        // Subsequent spread produces finite magnify events.
        let events = t.translate(
            WINDOW,
            1.0,
            &touch_event(2, TouchPhase::Moved, 150.0, 50.0),
            0.03,
        );
        assert!(events.iter().any(|e| matches!(
            e,
            InputEvent::Magnify { amount, phase: GesturePhase::Changed, .. }
            if amount.is_finite() && (*amount - 1.0).abs() < 1e-4
        )));
    }

    #[test]
    fn touch_cancel_and_focus_loss_emit_pointer_cancel_at_last_position() {
        let mut t = Translator::default();

        t.translate(
            WINDOW,
            1.0,
            &touch_event(7, TouchPhase::Started, 15.0, 25.0),
            0.0,
        );
        t.translate(
            WINDOW,
            1.0,
            &touch_event(7, TouchPhase::Moved, 15.0, 45.0),
            0.02,
        );

        // Cancelled at (0, 0) (e.g. WM_POINTERCAPTURECHANGED) falls back to last known position.
        assert_eq!(
            one(
                &mut t,
                1.0,
                &touch_event(7, TouchPhase::Cancelled, 0.0, 0.0),
                0.03
            ),
            InputEvent::PointerCancel {
                position: (15.0, 45.0),
                button: PointerButton::Left,
                source: PointerSource::Touch,
            }
        );

        // Focus loss while a touch is down also emits PointerCancel.
        t.translate(
            WINDOW,
            1.0,
            &touch_event(8, TouchPhase::Started, 30.0, 50.0),
            1.0,
        );
        assert_eq!(
            one(&mut t, 1.0, &WindowEvent::Focused(false), 1.05),
            InputEvent::PointerCancel {
                position: (30.0, 50.0),
                button: PointerButton::Left,
                source: PointerSource::Touch,
            }
        );
    }
}

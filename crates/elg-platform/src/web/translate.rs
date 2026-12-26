//! What a browser says of the keyboard, the buttons of the pointer and the wheel, told as the
//! platform tells them. Positions need nothing: they are in the points of the page, which are CSS
//! pixels, as they come.

use crate::translate::{Clicks, POINTS_PER_NOTCH, TouchTracker};
use crate::{InputEvent, Key, Modifiers, PointerButton, WindowId};

/// How far a line of a wheel that scrolls by lines goes, in points: browsers that scroll by lines
/// go three of them for a notch.
const POINTS_PER_LINE: f64 = POINTS_PER_NOTCH as f64 / 3.0;

/// How far a page of a wheel that scrolls by pages goes, in points.
const POINTS_PER_PAGE: f64 = 400.0;

/// The modifiers that a `KeyboardEvent` or a `MouseEvent` says are held.
pub fn modifiers_from(shift: bool, control: bool, alt: bool, meta: bool) -> Modifiers {
    Modifiers {
        shift,
        control,
        alt,
        super_key: meta,
    }
}

/// The character that a key makes without Shift, where `typed` is what a US keyboard makes with it. In another
/// layout the page has no way to know, and it is `typed`.
fn without_shift(code: &str, typed: char) -> char {
    match (code, typed) {
        ("Backquote", '~') => '`',
        ("Minus", '_') => '-',
        ("Equal", '+') => '=',
        ("BracketLeft", '{') => '[',
        ("BracketRight", '}') => ']',
        ("Backslash", '|') => '\\',
        ("Semicolon", ':') => ';',
        ("Quote", '"') => '\'',
        ("Comma", '<') => ',',
        ("Period", '>') => '.',
        ("Slash", '?') => '/',
        _ => typed,
    }
}

/// The key that `KeyboardEvent.key` (what it means in the layout of the user) and `.code` (where it
/// is on the keyboard) say. A letter is told by what it means, so that it is the letter that is
/// typed in any layout that has one; a digit by where it is, so that Shift+1 is still the 1 of the row
/// of digits; and punctuation by what it means, where Shift+/ of a US keyboard is still `/`. The keys of the
/// keypad, but Enter, and the modifier keys, are `Unknown`.
pub fn key_from_dom(code: &str, key: &str) -> Key {
    if let Some(digit) = code
        .strip_prefix("Digit")
        .and_then(|d| d.parse::<u8>().ok())
        && digit <= 9
    {
        return Key::Digit(digit);
    }

    let mut chars = key.chars();

    if let (Some(only), None) = (chars.next(), chars.next()) {
        if only == ' ' {
            return Key::Space;
        }

        if only.is_ascii_alphabetic() {
            return Key::Letter(only.to_ascii_uppercase());
        }

        if only.is_ascii_punctuation() && !code.starts_with("Numpad") {
            return Key::Symbol(without_shift(code, only));
        }
    }

    // In a layout with no Latin letters the key is where the letter would be.
    if let Some(letter) = code
        .strip_prefix("Key")
        .and_then(|rest| rest.chars().next())
        .filter(char::is_ascii_uppercase)
        && key.chars().count() == 1
    {
        return Key::Letter(letter);
    }

    if let Some(number) = key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok())
        && (1..=12).contains(&number)
    {
        return Key::Function(number);
    }

    match key {
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        "Backspace" => Key::Backspace,
        "Tab" => Key::Tab,
        "Delete" => Key::Delete,
        "Insert" => Key::Insert,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "ArrowLeft" => Key::Left,
        "ArrowRight" => Key::Right,
        "ArrowUp" => Key::Up,
        "ArrowDown" => Key::Down,
        "ContextMenu" => Key::Menu,
        _ => Key::Unknown,
    }
}

/// The text of a key that is held with AltGr, which a browser reports (as `getModifierState`) for
/// the key that types `@` or the euro sign on a layout that has it, and on Windows also as Control and
/// Alt held together, which make no text. A real shortcut of Control and Alt has no AltGr, and makes
/// none here. The key itself is still told with its modifiers.
pub fn altgr_text(altgr: bool, modifiers: Modifiers, text: Option<&str>) -> Option<&str> {
    if altgr && !modifiers.super_key {
        text.filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
    } else {
        None
    }
}

/// The text that a key makes, which is what `KeyboardEvent.key` is when it is one character, and
/// none for the names of keys (`"Enter"`, `"ArrowLeft"`).
pub fn text_of_key(key: &str) -> Option<&str> {
    let mut chars = key.chars();

    chars.next().filter(|_| chars.next().is_none()).map(|_| key)
}

/// The button that `MouseEvent.button` says.
pub fn button_from_dom(button: i16) -> PointerButton {
    match button {
        0 => PointerButton::Left,
        1 => PointerButton::Middle,
        2 => PointerButton::Right,
        _ => PointerButton::Other,
    }
}

/// How far the wheel went, as `(dx, dy, precise)`: the distances are in points and positive toward
/// the end of the content, as the DOM has them. `mode` is `WheelEvent.deltaMode`: pixels (0), which
/// the browser has converted for the device and so are fine ones, lines (1) and pages (2).
pub fn wheel_points(delta_x: f64, delta_y: f64, mode: u32) -> (f32, f32, bool) {
    let (scale, precise) = match mode {
        0 => (1.0, true),
        1 => (POINTS_PER_LINE, false),
        _ => (POINTS_PER_PAGE, false),
    };

    let points = |delta: f64| {
        let value = (delta * scale) as f32;

        if value.is_finite() { value } else { 0.0 }
    };

    (points(delta_x), points(delta_y), precise)
}

/// Whether the page keeps what the browser would do with a key: scrolling by it, moving the focus
/// with Tab. It does for the keys that an app uses for itself, and never for a shortcut of the
/// browser (those with Control or Command held) or a function key.
pub fn keeps_key_from_browser(key: Key, modifiers: Modifiers) -> bool {
    if modifiers.control || modifiers.super_key || modifiers.alt {
        return false;
    }

    matches!(
        key,
        Key::Tab
            | Key::Space
            | Key::Backspace
            | Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::PageUp
            | Key::PageDown
            | Key::Home
            | Key::End
    )
}

/// Whether the browser is kept from what it does with a key that comes to the text field of a window (the hidden
/// `<textarea>` that has the keyboard while text is typed): only Tab, which would take the keyboard out of the
/// window. What it does with the others is the field's text, which is how a space, a dead key or an IME's text comes.
pub fn field_keeps_key(key: Key) -> bool {
    key == Key::Tab
}

/// The text that an `input` event of the text field puts in, by its `inputType`: typed text and text that a
/// suggestion replaced. A pasted text comes with its `paste` event, and new lines and deletions with their keys.
pub fn text_of_input(input_type: &str, data: Option<String>) -> Option<String> {
    let typed = matches!(input_type, "insertText" | "insertReplacementText");

    data.filter(|text| typed && !text.is_empty())
}

/// Where the `index`th code unit of UTF-16 is in `text`, in bytes: the browser counts in UTF-16, and the app in
/// bytes. An index past the end, or inside a character, is the end of what comes before it.
pub fn byte_of_utf16(text: &str, index: u32) -> usize {
    let mut units = 0;

    for (byte, character) in text.char_indices() {
        units += character.len_utf16() as u32;

        if units > index {
            return byte;
        }
    }

    text.len()
}

/// Converts a DOM `PointerEvent.pointerId` into the `u64` contact key used by `TouchTracker`.
fn touch_id_of(pointer_id: i32) -> u64 {
    u64::from(u32::from_ne_bytes(pointer_id.to_ne_bytes()))
}

/// Translates DOM touch `PointerEvent`s for one window into [`InputEvent`]s, including 2-finger
/// pinch ([`InputEvent::Magnify`]) and twist ([`InputEvent::Rotate`]) gesture synthesis.
pub struct TouchTranslator {
    window: WindowId,
    tracker: TouchTracker,
    clicks: Clicks,
    last_position: (f32, f32),
}

impl TouchTranslator {
    pub fn new(window: WindowId) -> Self {
        Self {
            window,
            tracker: TouchTracker::default(),
            clicks: Clicks::default(),
            last_position: (0.0, 0.0),
        }
    }

    /// Translates a DOM `pointerdown` event with `pointerType === "touch"`.
    pub fn down(
        &mut self,
        pointer_id: i32,
        is_primary: bool,
        position: (f32, f32),
        modifiers: Modifiers,
        now: f64,
    ) -> Vec<InputEvent> {
        let mut events = Vec::new();

        // If the browser starts a new primary touch while old contacts never received up/cancel,
        // cancel the stale session cleanly first.
        if is_primary && self.tracker.has_active_touches() {
            events.extend(self.cancel_all());
        }

        events.extend(self.tracker.started(
            self.window,
            touch_id_of(pointer_id),
            position,
            modifiers,
            now,
            &mut self.clicks,
        ));

        if let Some(last) = self.tracker.last_position() {
            self.last_position = last;
        }

        events
    }

    /// Translates a DOM `pointermove` event with `pointerType === "touch"`.
    pub fn move_to(
        &mut self,
        pointer_id: i32,
        position: (f32, f32),
        modifiers: Modifiers,
    ) -> Vec<InputEvent> {
        let events = self.tracker.moved(
            self.window,
            touch_id_of(pointer_id),
            position,
            modifiers,
            &mut self.clicks,
        );

        if let Some(last) = self.tracker.last_position() {
            self.last_position = last;
        }

        events
    }

    /// Translates a DOM `pointerup` event with `pointerType === "touch"`.
    pub fn up(
        &mut self,
        pointer_id: i32,
        position: (f32, f32),
        modifiers: Modifiers,
    ) -> Vec<InputEvent> {
        let events = self.tracker.ended(
            self.window,
            touch_id_of(pointer_id),
            position,
            modifiers,
            &mut self.clicks,
        );

        if let Some(last) = self.tracker.last_position() {
            self.last_position = last;
        } else {
            self.last_position = position;
        }

        events
    }

    /// Translates a DOM `pointercancel` event with `pointerType === "touch"`.
    pub fn cancel(&mut self, pointer_id: i32, position: (f32, f32)) -> Vec<InputEvent> {
        self.tracker.cancelled(
            self.window,
            touch_id_of(pointer_id),
            position,
            self.last_position,
            &mut self.clicks,
        )
    }

    /// Cancels all active touches and any active synthesized 2-finger gesture (e.g. on blur or tab hide).
    pub fn cancel_all(&mut self) -> Vec<InputEvent> {
        self.tracker
            .cancel_all(self.window, self.last_position, &mut self.clicks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_field_keeps_only_tab_from_the_browser() {
        assert!(field_keeps_key(Key::Tab));

        for key in [
            Key::Space,
            Key::Backspace,
            Key::Enter,
            Key::Left,
            Key::Letter('A'),
        ] {
            assert!(!field_keeps_key(key), "{key:?}");
        }
    }

    #[test]
    fn typed_and_replaced_text_is_taken_and_the_rest_is_left_to_its_keys_and_events() {
        assert_eq!(
            text_of_input("insertText", Some("é".into())),
            Some("é".into())
        );
        assert_eq!(
            text_of_input("insertReplacementText", Some("word".into())),
            Some("word".into())
        );
        assert_eq!(
            text_of_input("insertFromPaste", Some("pasted".into())),
            None
        );
        assert_eq!(text_of_input("insertLineBreak", None), None);
        assert_eq!(text_of_input("deleteContentBackward", None), None);
        assert_eq!(text_of_input("insertText", Some(String::new())), None);
    }

    #[test]
    fn a_place_in_utf16_is_found_in_bytes() {
        // "a", "é" (2 bytes, 1 unit), "😀" (4 bytes, 2 units), "b".
        let text = "aé😀b";

        assert_eq!(byte_of_utf16(text, 0), 0);
        assert_eq!(byte_of_utf16(text, 1), 1);
        assert_eq!(byte_of_utf16(text, 2), 3);
        assert_eq!(byte_of_utf16(text, 3), 3);
        assert_eq!(byte_of_utf16(text, 4), 7);
        assert_eq!(byte_of_utf16(text, 5), 8);
        assert_eq!(byte_of_utf16(text, 99), 8);
    }

    #[test]
    fn a_letter_is_told_by_what_it_means_and_a_digit_by_where_it_is() {
        assert_eq!(key_from_dom("KeyA", "a"), Key::Letter('A'));
        assert_eq!(key_from_dom("KeyA", "A"), Key::Letter('A'));
        // In a layout where that key makes another letter, the letter it makes is told.
        assert_eq!(key_from_dom("KeyQ", "a"), Key::Letter('A'));
        // With no Latin letter on the key, where it is says which it is.
        assert_eq!(key_from_dom("KeyF", "\u{430}"), Key::Letter('F'));

        // Shift+1 makes "!" and is still the digit of the row.
        assert_eq!(key_from_dom("Digit1", "!"), Key::Digit(1));
        assert_eq!(key_from_dom("Digit0", "0"), Key::Digit(0));

        // The keys of the keypad but Enter are not told.
        assert_eq!(key_from_dom("Numpad5", "5"), Key::Unknown);
        assert_eq!(key_from_dom("NumpadEnter", "Enter"), Key::Enter);
    }

    #[test]
    fn punctuation_is_told_by_what_it_means_without_shift() {
        for (code, plain, shifted) in [
            ("Backquote", "`", "~"),
            ("Minus", "-", "_"),
            ("Equal", "=", "+"),
            ("BracketLeft", "[", "{"),
            ("BracketRight", "]", "}"),
            ("Backslash", "\\", "|"),
            ("Semicolon", ";", ":"),
            ("Quote", "'", "\""),
            ("Comma", ",", "<"),
            ("Period", ".", ">"),
            ("Slash", "/", "?"),
        ] {
            let expected = Key::Symbol(plain.chars().next().unwrap());

            assert_eq!(key_from_dom(code, plain), expected);
            assert_eq!(key_from_dom(code, shifted), expected);
        }

        // On a German keyboard this key makes "-", and Shift+7 makes "/".
        assert_eq!(key_from_dom("Slash", "-"), Key::Symbol('-'));
        assert_eq!(key_from_dom("Digit7", "/"), Key::Digit(7));
        // A letter that is not Latin is no punctuation, and the keypad is not told.
        assert_eq!(key_from_dom("Semicolon", "\u{f6}"), Key::Unknown);
        assert_eq!(key_from_dom("NumpadDivide", "/"), Key::Unknown);
    }

    #[test]
    fn named_and_function_keys_are_told_and_the_rest_are_not() {
        for (key, expected) in [
            ("Enter", Key::Enter),
            ("Escape", Key::Escape),
            ("Backspace", Key::Backspace),
            ("Tab", Key::Tab),
            (" ", Key::Space),
            ("Delete", Key::Delete),
            ("ArrowLeft", Key::Left),
            ("ArrowUp", Key::Up),
            ("PageDown", Key::PageDown),
            ("ContextMenu", Key::Menu),
            ("F1", Key::Function(1)),
            ("F12", Key::Function(12)),
        ] {
            assert_eq!(key_from_dom("", key), expected, "{key}");
        }

        for key in ["F13", "F0", "Shift", "Control", "Dead", "Unidentified", ""] {
            assert_eq!(key_from_dom("", key), Key::Unknown, "{key}");
        }
    }

    #[test]
    fn a_key_of_one_character_makes_text_and_the_name_of_a_key_does_not() {
        assert_eq!(text_of_key("a"), Some("a"));
        assert_eq!(text_of_key(" "), Some(" "));
        assert_eq!(text_of_key("\u{e9}"), Some("\u{e9}"));
        assert_eq!(text_of_key("Enter"), None);
        assert_eq!(text_of_key("ArrowLeft"), None);
        assert_eq!(text_of_key(""), None);
    }

    #[test]
    fn altgr_makes_text_and_a_shortcut_of_control_and_alt_does_not() {
        let held = modifiers_from(false, true, true, false);
        let command = modifiers_from(false, true, true, true);

        assert_eq!(altgr_text(true, held, Some("@")), Some("@"));
        assert_eq!(altgr_text(true, held, Some("\u{20ac}")), Some("\u{20ac}"));
        assert_eq!(altgr_text(true, Modifiers::default(), Some("@")), Some("@"));
        assert_eq!(altgr_text(true, held, None), None);
        assert_eq!(altgr_text(true, held, Some("\u{8}")), None);
        // Control and Alt on a layout with no AltGr: a shortcut.
        assert_eq!(altgr_text(false, held, Some("a")), None);
        assert_eq!(altgr_text(true, command, Some("a")), None);
    }

    #[test]
    fn buttons_are_told_by_their_number() {
        assert_eq!(button_from_dom(0), PointerButton::Left);
        assert_eq!(button_from_dom(1), PointerButton::Middle);
        assert_eq!(button_from_dom(2), PointerButton::Right);
        assert_eq!(button_from_dom(3), PointerButton::Other);
        assert_eq!(button_from_dom(-1), PointerButton::Other);
    }

    #[test]
    fn the_wheel_is_in_points_toward_the_end_and_fine_only_where_the_browser_gave_pixels() {
        assert_eq!(wheel_points(0.0, 100.0, 0), (0.0, 100.0, true));
        assert_eq!(wheel_points(-3.0, 0.0, 0), (-3.0, 0.0, true));
        assert_eq!(wheel_points(0.0, 3.0, 1), (0.0, 48.0, false));
        assert_eq!(wheel_points(0.0, 1.0, 2), (0.0, 400.0, false));
        assert_eq!(wheel_points(f64::NAN, f64::INFINITY, 0), (0.0, 0.0, true));
    }

    #[test]
    fn the_page_keeps_the_keys_an_app_uses_and_never_a_shortcut_of_the_browser() {
        let none = Modifiers::default();
        let control = modifiers_from(false, true, false, false);
        let command = modifiers_from(false, false, false, true);

        for key in [
            Key::Tab,
            Key::Space,
            Key::Left,
            Key::PageDown,
            Key::Backspace,
        ] {
            assert!(keeps_key_from_browser(key, none), "{key:?}");
            assert!(!keeps_key_from_browser(key, control), "{key:?}");
            assert!(!keeps_key_from_browser(key, command), "{key:?}");
        }

        // Letters, and the function keys, stay the browser's: reload, the tools, the address bar.
        assert!(!keeps_key_from_browser(Key::Letter('R'), none));
        assert!(!keeps_key_from_browser(Key::Function(5), none));
        assert!(!keeps_key_from_browser(Key::Function(12), none));
    }

    #[test]
    fn web_touch_translator_synthesizes_pinch_and_rotate_and_recovers_stale_primary() {
        use crate::{GesturePhase, PointerSource};

        let none = Modifiers::default();
        let mut touch = TouchTranslator::new(WindowId(1));

        // Single-finger tap works unaffected.
        let down = touch.down(1, true, (10.0, 20.0), none, 0.0);
        assert_eq!(
            down,
            vec![InputEvent::PointerButton {
                pressed: true,
                position: (10.0, 20.0),
                button: PointerButton::Left,
                clicks: 1,
                modifiers: none,
                source: PointerSource::Touch,
            }]
        );
        let moved = touch.move_to(1, (15.0, 25.0), none);
        assert_eq!(
            moved,
            vec![InputEvent::PointerMoved {
                position: (15.0, 25.0),
                modifiers: none,
                source: PointerSource::Touch,
            }]
        );
        let up = touch.up(1, (15.0, 25.0), none);
        assert_eq!(
            up,
            vec![InputEvent::PointerButton {
                pressed: false,
                position: (15.0, 25.0),
                button: PointerButton::Left,
                clicks: 1,
                modifiers: none,
                source: PointerSource::Touch,
            }]
        );

        // Two-finger simultaneous pinch + rotate.
        touch.down(10, true, (100.0, 100.0), none, 1.0);
        assert!(touch.down(11, false, (200.0, 100.0), none, 1.01).is_empty());

        // Move finger 11 to (100, 300): distance doubles (100 -> 200) and angle turns +90 deg clockwise.
        let combined = touch.move_to(11, (100.0, 300.0), none);
        assert!(matches!(combined[0], InputEvent::PointerCancel { .. }));
        assert!(combined.iter().any(|e| matches!(
            e,
            InputEvent::Magnify { amount, phase: GesturePhase::Changed, .. }
            if (*amount - 1.0).abs() < 1e-4
        )));
        assert!(combined.iter().any(|e| matches!(
            e,
            InputEvent::Rotate { degrees, phase: GesturePhase::Changed, .. }
            if (*degrees - 90.0).abs() < 1e-3
        )));

        // If a new primary touch arrives without up/cancel on the previous pair, cancel cleanly first.
        let recovered = touch.down(20, true, (5.0, 5.0), none, 2.0);
        assert_eq!(recovered.len(), 3, "{recovered:?}");
        assert!(matches!(
            recovered[0],
            InputEvent::Magnify {
                phase: GesturePhase::Cancelled,
                ..
            }
        ));
        assert!(matches!(
            recovered[1],
            InputEvent::Rotate {
                phase: GesturePhase::Cancelled,
                ..
            }
        ));
        assert!(matches!(
            recovered[2],
            InputEvent::PointerButton {
                pressed: true,
                position: (5.0, 5.0),
                source: PointerSource::Touch,
                ..
            }
        ));

        // Blur / tab-hide cancels active touch cleanly.
        assert_eq!(
            touch.cancel_all(),
            vec![InputEvent::PointerCancel {
                position: (5.0, 5.0),
                button: PointerButton::Left,
                source: PointerSource::Touch,
            }]
        );
    }
}

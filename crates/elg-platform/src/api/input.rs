//! What the user does with a window, as the platform tells it: the pointer, the wheel, keys and
//! text. Positions are in points of the window's content, from its top left corner, y down.

/// Which of the keys that change what other keys mean are held. The left and the right key of a
/// kind are not told apart, and lock keys are not here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    /// Command on macOS, the Windows key elsewhere.
    pub super_key: bool,
}

/// Whether the keyboard is used as on Apple's systems: Command makes shortcuts, Option moves by words, and shortcuts
/// are written with Apple's symbols. It is on macOS, and in a page in a browser on a Mac, an iPhone or an iPad, as the
/// browser says; a program for the web is the same on every system, so a build cannot say.
pub fn apple_keys() -> bool {
    cfg!(target_os = "macos") || crate::web::on_apple_system()
}

/// The modifier that the shortcuts of the system are made with: Command with Apple's keys, Control elsewhere.
pub fn primary_modifier() -> Modifiers {
    if apple_keys() {
        Modifiers {
            super_key: true,
            ..Modifiers::default()
        }
    } else {
        Modifiers {
            control: true,
            ..Modifiers::default()
        }
    }
}

/// The modifier that moves by words and deletes them in text: Option with Apple's keys, Control elsewhere.
pub fn word_modifier() -> Modifiers {
    if apple_keys() {
        Modifiers {
            alt: true,
            ..Modifiers::default()
        }
    } else {
        Modifiers {
            control: true,
            ..Modifiers::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Left,
    Middle,
    Right,
    Other,
}

/// What kind of pointing device produced a pointer event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PointerSource {
    #[default]
    Mouse,
    Touch,
    Pen,
}

/// Where a gesture that comes in steps is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GesturePhase {
    /// A plain event, that is not a step of a gesture.
    None,
    Began,
    Changed,
    Ended,
    Cancelled,
}

/// A key by what it means in the layout the user has, without the modifiers: Shift+1 is `Digit(1)`, and
/// Shift+/ is `Symbol('/')`.
/// Keys that are not here, and the modifier keys themselves, are `Unknown`; a modifier key goes with
/// the state of [`Modifiers`] it makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A letter of the Latin alphabet, always in upper case.
    Letter(char),
    /// A digit of the row above the letters, 0 to 9.
    Digit(u8),
    /// A key that types ASCII punctuation when no modifier is held: `Symbol('/')`, `Symbol('[')`. A layout that
    /// has the character only with Shift has no such key: `/` is on the 7 of a German keyboard, which is
    /// `Digit(7)` there.
    ///
    /// In a browser with Shift held, a key of a layout other than the US one can be told by the character that
    /// it makes with Shift, since a page is not told what it makes without.
    Symbol(char),
    /// A function key, 1 to 12.
    Function(u8),
    Enter,
    Escape,
    Backspace,
    Tab,
    Space,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Right,
    Up,
    Down,
    Menu,
    Unknown,
}

/// A drag of files or text from outside the app over one of its windows, as it goes: it begins,
/// moves, carries what it carries, and then ends in a drop or is called off.
#[derive(Debug, Clone, PartialEq)]
pub enum DropEvent {
    /// A drag begins, or a drop does and what it carried before is no longer what it carries.
    Begin,
    /// What kinds of payload the drag carries before the items themselves are readable (for
    /// example during `dragenter`/`dragover` in a browser).
    Kinds { files: bool, text: bool },
    /// Where the drag is over the window, in points.
    Position((f32, f32)),
    /// A file that it carries.
    File(std::path::PathBuf),
    /// Text that it carries. The window systems this runs on do not all give text.
    Text(String),
    /// The drag ended over the window, and what it carried is dropped.
    Complete,
    /// The drag left, or was given up, and nothing is dropped.
    Cancelled,
}

/// What happened to a window that the user did.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    /// Something dragged from outside the app goes over the window or is dropped on it.
    Drop(DropEvent),
    /// The pointer moved over the window. It is told as the pointer's entering too.
    PointerMoved {
        position: (f32, f32),
        modifiers: Modifiers,
        source: PointerSource,
    },
    PointerButton {
        pressed: bool,
        position: (f32, f32),
        button: PointerButton,
        /// 1 for a click, 2 for the second of two close together, and so on. A release says what
        /// its press said.
        clicks: u32,
        modifiers: Modifiers,
        source: PointerSource,
    },
    /// An active press was cancelled by the system (for example a touch interrupted by a system
    /// gesture or focus loss) without a release.
    PointerCancel {
        position: (f32, f32),
        button: PointerButton,
        source: PointerSource,
    },
    /// The pointer left the window.
    PointerLeft,
    /// The wheel or a touch pad scrolled. The distances are in points and positive toward the end of
    /// the content, to the right and down.
    Scroll {
        position: (f32, f32),
        dx: f32,
        dy: f32,
        /// Whether the distances are fine ones, as a touch pad gives, and not those of the notches
        /// of a wheel.
        precise: bool,
        phase: GesturePhase,
        /// Whether the distances are the coasting that follows a touch pad gesture.
        momentum: bool,
        /// When, in seconds on the clock of [`elg_core::seconds_now`].
        time: f64,
        modifiers: Modifiers,
    },
    /// A pinch of two fingers, which zooms.
    Magnify {
        position: (f32, f32),
        /// How much bigger the pinched thing became since the last event, as a fraction of its size:
        /// 0.1 is a tenth bigger and -0.1 a tenth smaller. 0 as the gesture begins and ends.
        amount: f32,
        phase: GesturePhase,
    },
    /// A twist of two fingers.
    Rotate {
        position: (f32, f32),
        /// How far it turned since the last event, in degrees, clockwise.
        degrees: f32,
        phase: GesturePhase,
    },
    Key {
        pressed: bool,
        key: Key,
        modifiers: Modifiers,
        /// The system repeats the key that is held down.
        repeat: bool,
    },
    /// Text to put in what has the keyboard, which text input was started for.
    TextCommit(String),
    /// Text that is being composed and is not final, with where the cursor is in it, in bytes. Empty
    /// text says the composing ended or was given up.
    TextComposition { text: String, cursor: usize },
}

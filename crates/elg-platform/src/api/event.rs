//! Platform events and turn scheduling.

use super::access::AccessibilityAction;
use super::input::InputEvent;
use super::window::WindowId;
use std::path::PathBuf;

/// Something that happened to a window, or to the program.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The window system ended the loop: nothing comes after this, and the program ends.
    Quit,
    /// A thread asked for a turn of the loop with the waker.
    Wake,
    /// The window's content needs to be shown again, whatever the window system's reason.
    Exposed(WindowId),
    /// The display is ready for the next frame of the window: the window system said so, after the frame that
    /// `Window::expect_frame_due` was called for was shown (a Wayland compositor does, by its frame callbacks).
    /// Only a window that has a clock of its own (`Window::has_frame_clock`) is told.
    FrameDue(WindowId),
    /// The window's content is this many pixels across and high now.
    Resized {
        window: WindowId,
        pixel_size: (u32, u32),
    },
    /// The window has this many pixels to a point now.
    ScaleChanged { window: WindowId, scale: f32 },
    /// The user, or the system, asks for the window to close. Nothing has closed yet.
    CloseRequested(WindowId),
    /// The window was moved on the screen.
    Moved(WindowId),
    /// The window has the keyboard focus, or no longer has it.
    FocusChanged { window: WindowId, focused: bool },
    /// The window can be seen, or is hidden or minimized.
    VisibilityChanged { window: WindowId, visible: bool },
    /// The person changed the colour scheme of the system for the window: dark is whether it is the dark
    /// one now.
    DarkModeChanged { window: WindowId, dark: bool },
    /// The person changed the system's reduced-motion preference for the window.
    ReducedMotionChanged { window: WindowId, reduced: bool },
    /// The person changed the system's dynamic accessibility text scale factor for the window.
    TextScaleChanged { window: WindowId, scale: f32 },
    /// The window's physical safe-area insets (in logical points) changed.
    SafeAreaInsetsChanged {
        window: WindowId,
        insets: elg_geometry::SafeAreaInsets,
    },
    /// The window is fullscreen now, or is no longer, whoever changed it: the program, the user or
    /// the system. It is told when the platform says so, and only when that differs from what it
    /// last said, so a request that is refused is not answered.
    FullscreenChanged { window: WindowId, fullscreen: bool },
    /// The window was maximized, or is as it was before it was.
    MaximizedChanged { window: WindowId, maximized: bool },
    /// The user did something with the window: the pointer, the wheel, a key or text.
    Input { window: WindowId, event: InputEvent },
    /// A screen reader wants the tree of the window: it is given by [`crate::Platform::update_accessibility`].
    AccessibilityRequested(WindowId),
    /// The screen readers of the window are gone: nothing more is wanted until one asks again.
    AccessibilityEnded(WindowId),
    /// A screen reader asks for something of a node of the tree that was given.
    AccessRequested {
        window: WindowId,
        target: u64,
        action: AccessibilityAction,
    },
    /// The person chose the item of the menus that has this id (`MenuEntry::id`), in this window: the one that had
    /// the keyboard, where the menus are the app's and not a window's.
    MenuChosen { window: WindowId, id: u32 },
    /// The operating system asked the app to open one or more URLs (for example via a custom URL
    /// scheme or deep link).
    OpenUrls(Vec<String>),
    /// The operating system asked the app to open one or more files (for example via file
    /// association or dropping files onto the app icon).
    OpenFiles(Vec<PathBuf>),
}

/// When a host that runs the turns of an app one at a time should run the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NextTurn {
    /// At once: something animates, or waits to be drawn or answered. A host with a display runs it
    /// at the pace of the display.
    Now,
    /// At this time on the clock of `elg_core::seconds_now`, or sooner if something happens.
    At(f64),
    /// When something happens: an event, or a call of the waker of the platform.
    OnEvent,
}

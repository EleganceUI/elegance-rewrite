//! The system's windows, through winit.
//!
//! winit hands its event loop's thread to a callback, and the events it delivers are collected in a
//! queue. There are two ways to be run by it:
//!
//! - **Pumped**: Elegance wants to wait for an event with a timeout, poll, and be woken by other
//!   threads, so the loop is pumped one turn at a time, which winit supports on Linux, Windows and
//!   macOS. Windows can only be made from inside a callback, so a request is made and the loop is
//!   pumped until it has been served. [`WinitPlatform::new`]; the tests of windows use it.
//! - **Hosted**: the loop runs the program (`hosted`): [`DesktopLoop`] owns it and calls the
//!   program's turns from `about_to_wait`, and windows are made at once, in the callback that
//!   runs the turn. The platform handle of such a run has no loop.

mod access;
mod chrome;
mod clipboard;
mod handler;
#[cfg(windows)]
mod handles;
mod hosted;
mod key_map;
mod main_thread;
mod menus;
mod monitors;
#[cfg(target_os = "macos")]
mod open_events;
mod platform;
mod popups;
mod presentation;
#[cfg(target_os = "macos")]
mod quitting;
#[doc(hidden)]
pub mod synthetic;
mod window;

pub use hosted::DesktopLoop;
pub use platform::WinitPlatform;
pub use presentation::vulkan_swapchain::stats as vulkan_swapchain_stats;

use crate::WindowId;
use handler::{Handler, Shared};
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether a platform exists: winit makes one event loop to a process.
static MADE: AtomicBool = AtomicBool::new(false);

/// Lets another platform be made when it is dropped, which is after everything the platform holds.
struct Made;

impl Drop for Made {
    fn drop(&mut self) {
        MADE.store(false, Ordering::SeqCst);
    }
}

/// Whether a window system can be reached from this process: see `system_has_display`.
pub(crate) fn display_available() -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    {
        true
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
    }
}

/// What another thread sends the loop: a wake, or what a screen reader did.
enum Wake {
    Plain,
    /// The display refreshed: the windows that wait for the tick of the display clock are told.
    Tick,
    Access(access::AccessEvent),
    /// An item of the menus that the system shows was chosen, in this window where the system says which.
    Menu {
        window: Option<WindowId>,
        id: u32,
    },
    /// The system's colour scheme changed, where winit does not say so (`chrome::color_scheme`): whether it is the
    /// dark one now.
    DarkMode(bool),
    /// The system's reduced-motion preference changed (`chrome::a11y_prefs`).
    ReducedMotion(bool),
    /// The system's accessibility text scale factor changed (`chrome::a11y_prefs`).
    TextScale(f32),
    /// The operating system asked the app to open one or more URLs.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    OpenUrls(Vec<String>),
    /// The operating system asked the app to open one or more files.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    OpenFiles(Vec<std::path::PathBuf>),
}

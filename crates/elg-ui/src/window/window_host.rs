//! The window a view is in, for views that act on it: a custom title bar, whose buttons close,
//! minimize and maximize it, and are drawn dimmed while it is not active.

use crate::environment::{EnvironmentKey, EnvironmentValues};
use elg_platform::TitleBar;
use std::rc::Rc;

/// What a window does for the views in it. The app makes it. The reads are tracked reads: a view
/// that reads one runs again when it changes.
pub trait WindowHost {
    /// Closes the window, as its close button does.
    fn close(&self);

    fn minimize(&self);

    /// Maximizes the window, or restores it if it is maximized.
    fn toggle_maximized(&self);

    /// Brings the window to the front and requests keyboard focus.
    fn focus(&self) {}

    fn is_maximized(&self) -> bool;

    /// Whether the window has the keyboard focus.
    fn is_active(&self) -> bool;

    /// Whether external files are currently being dragged over the window.
    fn is_dragging_files(&self) -> bool {
        false
    }

    /// What the frame of the window is.
    fn title_bar(&self) -> TitleBar;
}

/// The window that a view is in: a handle that does nothing for a view outside any window, and for
/// a window that has closed. Cheap to copy.
#[derive(Clone, Default)]
pub struct WindowRef(Option<Rc<dyn WindowHost>>);

impl WindowRef {
    /// A reference to the window `host` acts for.
    pub fn new(host: Rc<dyn WindowHost>) -> Self {
        Self(Some(host))
    }

    /// No window.
    pub fn none() -> Self {
        Self(None)
    }

    pub fn close(&self) {
        if let Some(host) = &self.0 {
            host.close();
        }
    }

    pub fn minimize(&self) {
        if let Some(host) = &self.0 {
            host.minimize();
        }
    }

    pub fn toggle_maximized(&self) {
        if let Some(host) = &self.0 {
            host.toggle_maximized();
        }
    }

    pub fn focus(&self) {
        if let Some(host) = &self.0 {
            host.focus();
        }
    }

    /// False outside any window.
    pub fn is_maximized(&self) -> bool {
        self.0.as_ref().is_some_and(|host| host.is_maximized())
    }

    /// True outside any window, so that what dims with the window is not dimmed for no reason.
    pub fn is_active(&self) -> bool {
        self.0.as_ref().is_none_or(|host| host.is_active())
    }

    /// Whether files from outside the app are currently being dragged over the window. A tracked
    /// read: views and effects that read it update when a file drag enters, leaves, is cancelled,
    /// or is dropped. False outside any window.
    pub fn is_dragging_files(&self) -> bool {
        self.0.as_ref().is_some_and(|host| host.is_dragging_files())
    }

    /// The system's frame outside any window.
    pub fn title_bar(&self) -> TitleBar {
        self.0
            .as_ref()
            .map_or(TitleBar::System, |host| host.title_bar())
    }
}

impl std::fmt::Debug for WindowRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "WindowRef(window)"
        } else {
            "WindowRef(none)"
        })
    }
}

/// The window the views are in, set by the window.
pub struct WindowKey;

impl EnvironmentKey for WindowKey {
    type Value = WindowRef;
    const NAME: &'static str = "elg.window";

    fn default_value(_: &EnvironmentValues) -> WindowRef {
        WindowRef::none()
    }
}

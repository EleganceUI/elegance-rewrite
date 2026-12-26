//! What views can read of the state of a window: whether it is maximized, whether it has the
//! focus, and whether external files are being dragged over it.

use elg_geometry::Rect;
use elg_platform::{DropEvent, MonitorInfo, TitleBar};
use elg_reactive::{State, without_scope};

/// The facts of one window, which the platform reports. They belong to the UI thread, and are states
/// that belong to no scope, so that a read in a view depends on them.
pub(crate) struct WindowFacts {
    maximized: State<bool>,
    active: State<bool>,
    /// Whether external files are currently being dragged over this window.
    dragging_files: State<bool>,
    /// Where the controls that the window system draws over the content are, in points from the top
    /// left corner of the content. Empty where there are none.
    controls: State<Rect>,
    /// Display monitor the window is currently on, if known.
    current_monitor: State<Option<MonitorInfo>>,
    title_bar: TitleBar,
}

impl Drop for WindowFacts {
    fn drop(&mut self) {
        self.maximized.dispose();
        self.active.dispose();
        self.dragging_files.dispose();
        self.controls.dispose();
        self.current_monitor.dispose();
    }
}

impl WindowFacts {
    pub fn new(title_bar: TitleBar) -> Self {
        Self {
            maximized: without_scope(|| State::new(false)),
            active: without_scope(|| State::new(false)),
            dragging_files: without_scope(|| State::new(false)),
            controls: without_scope(|| State::new(Rect::default())),
            current_monitor: without_scope(|| State::new(None)),
            title_bar,
        }
    }

    /// Whether the window is maximized. A read that effects and computed values depend on.
    pub fn maximized(&self) -> bool {
        self.maximized.get()
    }

    /// Whether the window has the keyboard focus: the window of the app that is in front. A tracked
    /// read.
    pub fn active(&self) -> bool {
        self.active.get()
    }

    /// Whether external files are currently being dragged over the window. A tracked read.
    pub fn dragging_files(&self) -> bool {
        self.dragging_files.get()
    }

    pub fn title_bar(&self) -> TitleBar {
        self.title_bar
    }

    /// Where the controls of the window system over the content are. A tracked read.
    pub fn controls(&self) -> Rect {
        self.controls.get()
    }

    /// Says where they are now. A state that is set to what it is is not a change.
    pub fn set_controls(&self, frame: Rect) {
        self.controls.set(frame);
    }

    /// Information about the display monitor the window is currently on. A tracked read.
    pub fn current_monitor(&self) -> Option<MonitorInfo> {
        self.current_monitor.get()
    }

    pub fn set_current_monitor(&self, monitor: Option<MonitorInfo>) {
        self.current_monitor.set(monitor);
    }

    /// The window is gone: it is not maximized, has no focus, and has no active drag. Handles that
    /// outlive it read that.
    pub fn gone(&self) {
        self.maximized.set(false);
        self.active.set(false);
        self.dragging_files.set(false);
        self.controls.set(Rect::default());
        self.current_monitor.set(None);
    }

    pub fn set_maximized(&self, maximized: bool) {
        self.maximized.set(maximized);
    }

    pub fn set_active(&self, active: bool) {
        self.active.set(active);
    }

    /// Updates [`dragging_files`](Self::dragging_files) from a platform [`DropEvent`].
    pub fn note_drop(&self, event: &DropEvent) {
        match event {
            DropEvent::File(_) => self.dragging_files.set(true),
            DropEvent::Kinds { files, .. } => self.dragging_files.set(*files),
            DropEvent::Cancelled | DropEvent::Complete => self.dragging_files.set(false),
            DropEvent::Begin | DropEvent::Position(_) | DropEvent::Text(_) => {}
        }
    }
}

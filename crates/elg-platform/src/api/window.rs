//! Window descriptors, handles, and the [`Window`] trait.

use super::controls;
use super::edges::ResizeEdge;
use elg_core::Error;
use elg_geometry::{Point, Rect, Size};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

/// Information about a physical or logical display monitor.
///
/// Positions and sizes are in logical points.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    /// Human-readable display name reported by the system, if available.
    pub name: Option<String>,
    /// Full bounds of the display in logical desktop coordinates.
    pub bounds: Rect,
    /// Usable work area in logical desktop coordinates (excluding taskbars, docks, and menu bars
    /// where the system reports them; equals `bounds` otherwise).
    pub work_area: Rect,
    /// Pixels per logical point on this monitor.
    pub scale_factor: f32,
    /// Refresh rate in thousandths of a hertz (for example `60_000` for 60 Hz), if known.
    pub refresh_rate_millihertz: Option<u32>,
    /// Whether this is the system's primary display.
    pub is_primary: bool,
}

impl MonitorInfo {
    /// Top-left position of the monitor in logical desktop coordinates.
    pub fn position(&self) -> Point {
        Point::new(self.bounds.x, self.bounds.y)
    }

    /// Logical width and height of the monitor in points.
    pub fn size(&self) -> Size {
        self.bounds.size()
    }
}

/// Names a window to the platform. Ids are made by the platform and not used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub u32);

/// What makes a window a popup of another: it has no title bar or border, is above its parent, and
/// is not given the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupSpec {
    /// The window that it is a popup of, and that it is placed relative to.
    pub parent: WindowId,
    /// A tooltip, which the window system may treat differently from a menu.
    pub tooltip: bool,
}

/// What the frame of a window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TitleBar {
    /// The window system's own title bar and frame.
    #[default]
    System,
    /// No frame and no title bar: the app draws what it wants, and says which of its views drag the
    /// window and where its edges are. On macOS the window keeps its edges and its shadow, and loses
    /// its title and its buttons.
    Hidden,
    /// The content goes under the title bar and the controls of the system stay over it, as the
    /// traffic lights do on macOS. There the app says which of its views drag the window, as with
    /// `Hidden`: the title bar does not, or a press on a button in it would. Where there is no such
    /// thing it is the same as `System`.
    Integrated,
}

/// What a window system draws behind a window that is see-through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowMaterial {
    #[default]
    None,
    Sidebar,
    UnderWindow,
    Mica,
    Acrylic,
}

/// The shape of the mouse pointer over a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cursor {
    /// The arrow.
    #[default]
    Default,
    /// A hand, over what can be clicked.
    Pointer,
    /// The I-beam, over text.
    Text,
    Crosshair,
    Move,
    /// Busy: nothing can be done until it is over.
    Wait,
    /// Busy, but input still works.
    Progress,
    ResizeHorizontal,
    ResizeVertical,
    /// The corners from the top left to the bottom right.
    ResizeNwse,
    /// The corners from the top right to the bottom left.
    ResizeNesw,
    NotAllowed,
}

/// How a window is asked for. Sizes are in points.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowDesc {
    pub title: String,
    /// The size of the part of the window that has content, `(width, height)`.
    pub size: (f32, f32),
    /// The smallest the window may be made, if it has one.
    pub min_size: Option<(f32, f32)>,
    /// Where the top left corner of the window's frame goes on the desktop, as [`Window::position`] says where one
    /// was: in the window system's own units, to be given back and not worked out. None: where the window system puts
    /// a new window (Windows puts each a little lower and to the right of the last). A window system that places the
    /// windows itself (Wayland, the web) leaves it.
    pub position: Option<(i32, i32)>,
    pub resizable: bool,
    /// Whether to ask once, as the window is made, for it to be fullscreen. Whether it is is told by
    /// [`crate::Event::FullscreenChanged`].
    pub fullscreen: bool,
    /// Set for a popup, which is borderless, transparent and above its parent, and is placed with
    /// [`crate::Platform::set_popup_frame`]. Only where [`crate::Platform::supports_popups`] says so.
    pub popup: Option<PopupSpec>,
    pub title_bar: TitleBar,
    /// Whether what is behind the content shows through where it is clear. Where the window system
    /// cannot, the window is opaque.
    pub transparent: bool,
    /// What the window system draws behind the content, for a window that is see-through. Not every
    /// platform draws one: it is as `None` where it does not.
    pub material: WindowMaterial,
    /// With [`TitleBar::Integrated`]: where the controls that the window system draws over the content
    /// go, as the first one's top left corner in points from the top left corner of the content (the
    /// others follow it). None: where the system puts them. Only macOS draws its controls over the
    /// content, so only macOS uses it.
    pub system_controls_position: Option<(f32, f32)>,
}

impl Default for WindowDesc {
    fn default() -> Self {
        Self {
            title: "Elegance".into(),
            size: (1280.0, 720.0),
            min_size: None,
            position: None,
            resizable: true,
            fullscreen: false,
            popup: None,
            title_bar: TitleBar::System,
            transparent: false,
            material: WindowMaterial::None,
            system_controls_position: None,
        }
    }
}

/// The handles of a window, which name it to the graphics system without owning it.
#[derive(Clone)]
pub struct Handles {
    pub display: RawDisplayHandle,
    pub window: RawWindowHandle,
    /// How the render thread makes the surface of the window, where the system lets only the thread of the
    /// window touch what a surface is made from (macOS): made here, on that thread.
    pub surface: Option<elg_render::gpu::SurfaceSource>,
    /// Where the frames of the window that are shown in step with a change of the window system go, where that is not
    /// its surface (Windows).
    pub step: Option<std::sync::Arc<dyn elg_render::gpu::StepTarget>>,
    /// Custom swapchain factory where the platform manages presentation directly (Linux Vulkan).
    pub swapchain: Option<elg_render::gpu::SwapchainMaker>,
}

impl std::fmt::Debug for Handles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Handles")
            .field("display", &self.display)
            .field("window", &self.window)
            .field("surface", &self.surface.is_some())
            .field("step", &self.step.is_some())
            .field("swapchain", &self.swapchain.is_some())
            .finish()
    }
}

impl Handles {
    /// The window as the render thread knows it.
    ///
    /// # Safety
    ///
    /// The window and its display must stay valid until after every surface made from it has been dropped.
    pub unsafe fn raw_window(&self) -> elg_render::gpu::RawWindow {
        // SAFETY: the caller keeps the window valid.
        unsafe { elg_render::gpu::RawWindow::new(self.display, self.window) }
            .with_source(self.surface.clone())
            .with_step(self.step.clone())
            .with_swapchain(self.swapchain.clone())
    }
}

/// A window of the system.
pub trait Window {
    fn id(&self) -> WindowId;

    /// The size of the content in pixels.
    fn pixel_size(&self) -> (u32, u32);

    /// Where the top left corner of the window's frame is on the desktop, for [`WindowDesc::position`] to put a window
    /// there again; none where the window system does not say (Wayland, the web).
    fn position(&self) -> Option<(i32, i32)> {
        None
    }

    /// Pixels to a point.
    fn scale(&self) -> f32;

    /// Whether the window can be seen: it is shown, and not minimized.
    fn visible(&self) -> bool;

    /// Whether the system is set to its dark colour scheme for this window, where the system has one
    /// and says: None where it does not (the content is light then).
    fn dark_mode(&self) -> Option<bool> {
        None
    }

    /// Whether the user has enabled reduced motion in the operating system or browser.
    fn reduced_motion(&self) -> bool {
        false
    }

    /// The system's accessibility text scale factor for this window (1.0 is default).
    fn text_scale(&self) -> f32 {
        1.0
    }

    /// Physical safe-area insets of this window in logical points (for notches, rounded corners,
    /// title bars, or system overlays).
    fn safe_area_insets(&self) -> elg_geometry::SafeAreaInsets {
        elg_geometry::SafeAreaInsets::ZERO
    }

    /// How often the screen the window is on refreshes, in thousandths of a hertz, where the system says.
    fn refresh_millihertz(&self) -> Option<u32> {
        None
    }

    /// Information about the display this window is currently on, if known.
    fn current_monitor(&self) -> Option<MonitorInfo> {
        None
    }

    fn set_title(&self, title: &str);

    /// Shows the window. Windows are made hidden, drawn in, and shown once their first frame is in what the window
    /// system shows, so that none appears blank and a window comes up with its content in the window system's
    /// animation of a window that opens. A window that was put on the screen unseen
    /// ([`show_unseen`](Self::show_unseen)) is let be seen.
    fn show(&self);

    /// Called before the first frame of a window is drawn. Where the window system keeps nothing that is drawn in a
    /// window that is not on the screen (X11), the window is put there, unseen where the window system can keep it so,
    /// and [`show`](Self::show) lets it be seen. Nothing elsewhere: the window is drawn in while it is hidden.
    fn show_unseen(&self) {}

    /// The colour that the window system shows in the window where the app has no frame: before the first frame is
    /// shown, while the window opens and closes, and past a frame that is smaller than the window. A colour that is not
    /// opaque is not taken: a window that shows what is behind it has none. Nothing where the window system shows
    /// nothing of a window without a frame.
    fn set_background(&self, _color: elg_paint::Color) {}

    /// Whether the first frame of the window, drawn while it is hidden, is held for the thread of the window to present
    /// as the window is shown (`hand_over` of the render thread's frame), and not presented by the render thread. Where
    /// the window system shows the window's own surface, and not the app's, as it composes a window that it shows anew
    /// (Windows, where the frame is copied into that surface), the window then comes up with its first frame in it.
    fn hands_first_frame_over(&self) -> bool {
        false
    }

    fn hide(&self);

    /// Whether [`hide`](Self::hide) takes the window off the screen, and [`show`](Self::show) puts it there again. The
    /// window system may have no way to (Wayland).
    fn can_hide(&self) -> bool {
        true
    }

    /// Whether the window has a clock: it says when the display is ready for the next frame of the window
    /// ([`crate::Event::FrameDue`]), once for each frame that was asked for with [`expect_frame_due`](Self::expect_frame_due).
    /// The clock is the window system's where it gives one (a Wayland compositor's frame callbacks), and otherwise the
    /// display's refresh where the system lets a program hear it. Where there is none (the default), whoever builds
    /// the frames keeps the pace.
    fn has_frame_clock(&self) -> bool {
        false
    }

    /// Whether the window system is changing the window now (the person drags it to a new size) and has each frame of
    /// it given by the thread of the window, so that the frame and the change are shown together: while it is, a frame
    /// of the window is built at once for each change ([`crate::Host::frame_in_step`]) and its image is handed back to this
    /// thread to be presented, not presented by the render thread. False by default, and where the system does not.
    fn frames_in_step(&self) -> bool {
        false
    }

    /// Whether, while its frames are in step ([`frames_in_step`](Self::frames_in_step)), the images of the window are
    /// given to the window system by the thread of the window and not by the render thread: where the window system
    /// takes an image with its change only from that thread (macOS, whose layer then presents in the transaction that
    /// AppKit commits; Windows, whose window manager shows an image of a swapchain of the copy model, presented in its
    /// modal loop, with the size of the window). Elsewhere the render thread presents them, and the thread of the window
    /// waits for that. A
    /// swapchain of DX12 or Vulkan must have every image that it gave presented, so an image is handed over only where
    /// this says so. False by default.
    fn hands_frames_over(&self) -> bool {
        false
    }

    /// Whether every image of the window—including steady-state frames and background redraws—is
    /// handed back to the thread of the window to be presented instead of being presented directly
    /// by the render thread. On Wayland, `winit` updates `wp_viewport` destination and window
    /// geometry on this thread as `configure` arrives; presenting from the render thread would race
    /// those pending updates and commit an old-size buffer onto a new-size viewport. False by
    /// default.
    fn hands_all_frames_over(&self) -> bool {
        false
    }

    /// Asks for [`crate::Event::FrameDue`] to come when the frame that is about to be posted has been shown and the display
    /// is ready for the one after. Called before the frame is posted, so that the window system ties its answer to
    /// the present of that frame: it does nothing where the window has no clock. Only for a window that is shown
    /// ([`visible`](Self::visible)): the frame of one that is not is never committed, and a tick that is asked for
    /// then would hold back the redraw that showing the window brings.
    fn expect_frame_due(&self) {}

    /// Asks for the content to be this many points across and high. The system may do otherwise;
    /// [`crate::Event::Resized`] says what it did.
    fn request_size(&self, size: (f32, f32));

    /// Asks for the window to be fullscreen, which is the whole of the display it is on without the
    /// decorations of a window, or to be so no longer. It does not wait, and does not say how it
    /// went: [`crate::Event::FullscreenChanged`] does, if the window system changes anything. The size and
    /// the position the window has after leaving fullscreen are the window system's.
    fn request_fullscreen(&self, fullscreen: bool);

    /// Asks for the window to be minimized, as its title bar button does. A window system that has
    /// no such thing leaves it as it is.
    fn request_minimize(&self) {}

    /// Asks for the window to be maximized, or to be as it was if it is: what the zoom button of a
    /// title bar does.
    fn request_toggle_maximize(&self) {}

    /// Sets the shape of the mouse pointer while it is over the window. Where the window system has
    /// no such shape the arrow is shown.
    fn set_cursor(&self, cursor: Cursor) {
        let _ = cursor;
    }

    /// Starts moving the window with the pointer, as a press on its title bar does, and lets it go
    /// when the button is released. Only for a press of the left button that has just happened; a
    /// window system that has no such thing leaves it as it is.
    fn request_drag_move(&self) {}

    /// Whether the window system moves the window itself from the regions given to
    /// [`set_drag_areas`](Self::set_drag_areas), so the app need not call
    /// [`request_drag_move`](Self::request_drag_move) on press.
    fn uses_drag_areas(&self) -> bool {
        false
    }

    /// Tells the window system which rectangles of the content, in points from its top left corner,
    /// move the window when dragged, where the window system tracks drag regions ahead of time
    /// (macOS, for [`TitleBar::Integrated`] and [`TitleBar::Hidden`]). Elsewhere this does nothing.
    fn set_drag_areas(&self, areas: &[elg_geometry::Rect]) {
        let _ = areas;
    }

    /// The same for resizing the window by `edge`.
    fn request_drag_resize(&self, edge: ResizeEdge) {
        let _ = edge;
    }

    /// Whether the window is maximized now, which is what [`crate::Event::MaximizedChanged`] says changed.
    fn is_maximized(&self) -> bool {
        false
    }

    /// What a double press on the title bar of a window does, as the person set it where the system
    /// has a setting for it. Where it has none a double press maximizes.
    fn title_bar_double_click(&self) -> controls::DoubleClick {
        controls::DoubleClick::Maximize
    }

    /// Where the controls that the window system draws over the content are, in points from the top
    /// left corner of the content, for views to leave room for them. Empty where it draws none over
    /// the content, and while the window is fullscreen. It is as the window system has them now, and
    /// is looked at again when asked.
    fn system_controls_frame(&self) -> elg_geometry::Rect {
        elg_geometry::Rect::default()
    }

    /// Brings the window to the front and asks the window system to give it keyboard focus,
    /// unminimizing it first where supported. On Wayland (and other systems that restrict focus
    /// stealing) this may be ignored by the compositor.
    fn focus(&self) {}

    /// Asks the window system to bring the person's attention to the app, which is in the
    /// background: the icon bounces, or the button of the taskbar flashes, once or, if `critical`,
    /// until the app is active. A window system that has no such thing leaves it as it is.
    fn request_attention(&self, critical: bool) {
        let _ = critical;
    }

    /// Starts text input in the window, so that [`crate::InputEvent::TextCommit`] and
    /// [`crate::InputEvent::TextComposition`] come for what the user types. `secure`: what is typed is not
    /// to be learned by the system, as for a password.
    fn start_text_input(&self, secure: bool);

    /// Ends what [`start_text_input`](Self::start_text_input) started.
    fn stop_text_input(&self);

    /// Says where text is being put, for the system to put what it shows next to it: the rectangle
    /// `(x, y, width, height)` in points, and where the cursor is in it across.
    fn set_text_input_area(&self, area: (f32, f32, f32, f32), cursor: f32);

    /// Asks for the window to close, as the user does: [`crate::Event::CloseRequested`] follows.
    fn request_close(&self);

    /// The handles of the window, for making a surface to draw in.
    fn handles(&self) -> Result<Handles, Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_info_exposes_logical_position_and_size() {
        let info = MonitorInfo {
            name: Some("Primary".to_owned()),
            bounds: Rect::new(100.0, 20.0, 1920.0, 1080.0),
            work_area: Rect::new(100.0, 20.0, 1920.0, 1040.0),
            scale_factor: 2.0,
            refresh_rate_millihertz: Some(60_000),
            is_primary: true,
        };

        assert_eq!(info.position(), Point::new(100.0, 20.0));
        assert_eq!(info.size(), Size::new(1920.0, 1080.0));
    }
}

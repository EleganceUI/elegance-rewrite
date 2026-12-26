//! A winit window and its [`Window`] trait implementation.

use super::access;
use super::chrome::{
    a11y_prefs, background, color_scheme, controls as system_controls, moving, safe_area,
};
use super::monitors;
use super::popups as popup_window;
use super::presentation::{cloak, composition, display_clock, live_resize};
use crate::{Cursor, Handles, MonitorInfo, ResizeEdge, Window, WindowId};
use elg_core::Error;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::window::{Fullscreen, ImePurpose};

/// The sizes that a program asked of its windows, in points, and have not been asked of the window system.
pub(super) type SizeRequests = Rc<RefCell<Vec<(WindowId, (f32, f32))>>>;

pub(super) struct WinitWindow {
    /// The controls that the window system draws over the content, for a window whose content
    /// covers its title bar. None for a window that has none, which is any window but a macOS one with
    /// an integrated title bar. Declared before `window` so it stops watching before the window closes.
    pub(super) controls: Option<system_controls::SystemControls>,
    /// The server-side drag region exclusions for a window whose content covers its title bar
    /// (macOS, `Integrated` and `Hidden`). Declared before `window` so subviews detach before close.
    pub(super) drag_areas: Option<RefCell<moving::DragAreas>>,
    /// The visual of DirectComposition that the window's images are shown in, and the swapchain of the copy model that
    /// its frames in step go to (Windows). Declared before `window` so COM targets/swapchains release
    /// before `DestroyWindow`.
    pub(super) composition: Option<composition::Composition>,
    /// How the render thread makes the surface of the window, where only the thread of the window can reach what a
    /// surface is made from. Made once, as the window is, on that thread: a layer is added to the view each time one
    /// is asked for, and a view with several lies under the one that is drawn in. Declared before `window` because on
    /// Windows this closure holds `Arc<composition::Shared>` and must drop before `DestroyWindow` so `Visual::drop`
    /// detaches while the `HWND` is still live.
    pub(super) surface: Option<elg_render::gpu::SurfaceSource>,
    /// The resizes by hand of the window, while which its frames are shown in step with its size.
    /// Declared before `window` so macOS notification observers unregister before `[NSWindow close]`.
    pub(super) live_resize: Option<live_resize::LiveResize>,
    /// What the window system keeps of a popup of its own (`popup_window`). Declared before `window`
    /// so popup tracking cleans up before the OS window closes.
    pub(super) popup: Option<popup_window::PopupWindow>,
    pub(super) id: WindowId,
    pub(super) window: winit::window::Window,
    /// Whether a `Resized` event arrived during the current Windows modal size/move loop,
    /// distinguishing a border resize (which needs frames in step) from a pure title-bar move.
    pub(super) modal_resized: Cell<bool>,
    /// Whether this window is on a Wayland compositor, where all frames are presented on the UI
    /// thread so commits never race `winit`'s `wp_viewport` / geometry updates on `configure`.
    pub(super) wayland: bool,
    /// Whether the program has shown the window, as winit cannot always say.
    pub(super) shown: Cell<bool>,
    /// Whether the window is on the screen and kept from being seen (`cloak`) until its first frame is shown.
    pub(super) cloaked: Cell<bool>,
    /// Where a request to close the window is put, to be told as the user's is.
    pub(super) closes: Rc<RefCell<Vec<WindowId>>>,
    /// Whether the window system says the window is covered or otherwise cannot be seen.
    pub(super) occluded: Cell<bool>,
    /// What was last told of whether the window is fullscreen.
    pub(super) fullscreen_told: Cell<bool>,
    /// What was last told of whether the window is maximized.
    pub(super) maximized_told: Cell<bool>,
    /// What was last told of whether the window is minimized.
    pub(super) minimized_told: Cell<bool>,
    /// What was last told of the window's physical safe-area insets.
    pub(super) safe_area_told: Cell<elg_geometry::SafeAreaInsets>,
    /// Whether the program has started text input in the window.
    pub(super) text_input: Cell<bool>,
    /// What gives the tree of the window to the screen readers of the system.
    /// None for a popup, which screen readers are not told of. Kept AFTER `window` so Windows
    /// delivers `WM_NCDESTROY` before `SubclassingAdapter` drops and avoids corrupting `SetWindowSubclass`.
    pub(super) access: Option<RefCell<access::AccessAdapter>>,
    /// The window that this is a popup of, if it is one.
    pub(super) popup_parent: Option<WindowId>,
    /// Whether the window has a clock: the window system's own (a Wayland compositor's frame callbacks), or else the
    /// display's (`ticks`).
    pub(super) frame_clock: bool,
    /// The clock of the display that ticks for the window, where the window system gives it none of its own.
    pub(super) ticks: Option<Rc<display_clock::DisplayClock>>,
    /// A frame was asked for with `expect_frame_due` and the clock has not ticked: the next redraw that winit delivers
    /// is that tick, and not the window being exposed.
    pub(super) expecting_frame: Cell<bool>,
    /// Where a size that is asked of the window is put, in a program that pumps the loop: see `Shared::size_requests`.
    /// None where the program is run by the loop, whose calls are all made in callbacks.
    pub(super) deferred_sizes: Option<SizeRequests>,
}

impl WinitWindow {
    /// Whether Windows' modal size/move loop is currently resizing this window (not merely moving
    /// it by its title bar). Clears `modal_resized` as soon as the modal loop exits.
    pub(super) fn in_modal_resize(&self) -> bool {
        let modal = live_resize::in_modal_loop(&self.window);

        if !modal {
            self.modal_resized.set(false);
        }

        modal && self.modal_resized.get()
    }

    /// Whether the window is maximized. A popup never is, and winit is not asked of one: on macOS it answers for a
    /// window without a frame by giving it a title bar and a border for a moment, which moves its content by the
    /// height of the title bar and back each time and cuts off a press that AppKit follows, whose release was lost.
    pub(super) fn maximized(&self) -> bool {
        self.popup_parent.is_none() && self.window.is_maximized()
    }

    /// Waits until what was presented for the window is in what the window system shows: two refreshes of the display,
    /// by its clock where it has one, and by its rate (or 60 a second) where not.
    fn wait_until_composed(&self) {
        const REFRESHES: u32 = 2;

        if let Some(ticks) = &self.ticks {
            ticks.wait_refreshes(u64::from(REFRESHES), std::time::Duration::from_millis(100));

            return;
        }

        let millihertz = self
            .refresh_millihertz()
            .filter(|rate| *rate >= 1_000)
            .unwrap_or(60_000);

        std::thread::sleep(std::time::Duration::from_secs_f64(
            f64::from(REFRESHES) * 1_000.0 / f64::from(millihertz),
        ));
    }
}

/// The direction winit resizes in for an edge.
fn resize_direction(edge: ResizeEdge) -> winit::window::ResizeDirection {
    use winit::window::ResizeDirection;

    match edge {
        ResizeEdge::Top => ResizeDirection::North,
        ResizeEdge::Bottom => ResizeDirection::South,
        ResizeEdge::Left => ResizeDirection::West,
        ResizeEdge::Right => ResizeDirection::East,
        ResizeEdge::TopLeft => ResizeDirection::NorthWest,
        ResizeEdge::TopRight => ResizeDirection::NorthEast,
        ResizeEdge::BottomLeft => ResizeDirection::SouthWest,
        ResizeEdge::BottomRight => ResizeDirection::SouthEast,
    }
}

/// The shape winit shows for a cursor.
fn cursor_icon(cursor: Cursor) -> winit::window::CursorIcon {
    use winit::window::CursorIcon;

    match cursor {
        Cursor::Default => CursorIcon::Default,
        Cursor::Pointer => CursorIcon::Pointer,
        Cursor::Text => CursorIcon::Text,
        Cursor::Crosshair => CursorIcon::Crosshair,
        Cursor::Move => CursorIcon::Move,
        Cursor::Wait => CursorIcon::Wait,
        Cursor::Progress => CursorIcon::Progress,
        Cursor::ResizeHorizontal => CursorIcon::EwResize,
        Cursor::ResizeVertical => CursorIcon::NsResize,
        Cursor::ResizeNwse => CursorIcon::NwseResize,
        Cursor::ResizeNesw => CursorIcon::NeswResize,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
    }
}

impl Window for WinitWindow {
    fn id(&self) -> WindowId {
        self.id
    }

    fn pixel_size(&self) -> (u32, u32) {
        let size = self.window.inner_size();

        (size.width, size.height)
    }

    fn scale(&self) -> f32 {
        self.window.scale_factor() as f32
    }

    fn position(&self) -> Option<(i32, i32)> {
        let at = self.window.outer_position().ok()?;

        Some((at.x, at.y))
    }

    fn refresh_millihertz(&self) -> Option<u32> {
        self.window.current_monitor()?.refresh_rate_millihertz()
    }

    fn current_monitor(&self) -> Option<MonitorInfo> {
        let monitor = self.window.current_monitor()?;
        let primary = self.window.primary_monitor();

        Some(monitors::from_winit(&monitor, primary.as_ref()))
    }

    fn visible(&self) -> bool {
        self.shown.get() && !self.occluded.get() && !self.window.is_minimized().unwrap_or(false)
    }

    fn dark_mode(&self) -> Option<bool> {
        self.window
            .theme()
            .map(|theme| theme == winit::window::Theme::Dark)
            .or_else(color_scheme::dark)
    }

    fn reduced_motion(&self) -> bool {
        a11y_prefs::reduced_motion()
    }

    fn text_scale(&self) -> f32 {
        a11y_prefs::text_scale()
    }

    fn safe_area_insets(&self) -> elg_geometry::SafeAreaInsets {
        if self.popup_parent.is_some() {
            elg_geometry::SafeAreaInsets::ZERO
        } else {
            safe_area::insets_of(&self.window)
        }
    }

    fn set_title(&self, title: &str) {
        self.window.set_title(title);
    }

    fn show(&self) {
        // Put on the screen unseen, and drawn in since: it is let be seen.
        if self.cloaked.replace(false) {
            self.wait_until_composed();
            cloak::set_cloaked(&self.window, false);

            return;
        }

        if self.shown.replace(true) {
            return;
        }

        // What was drawn in it while it was hidden reaches the window system before it is shown, so that it comes up
        // with it, in the window system's animation of a window that opens.
        if !cloak::shown_with_its_frame(&self.window) {
            elg_core::elg_zone!("wait until the window system has the first frame");

            self.wait_until_composed();
        }

        self.window.set_visible(true);
        background::shown(&self.window);

        if let Some(popup) = &self.popup {
            popup.shown();
        }
    }

    fn set_background(&self, color: elg_paint::Color) {
        background::set(&self.window, color);
    }

    fn hands_first_frame_over(&self) -> bool {
        !self.shown.get()
            && self
                .composition
                .as_ref()
                .is_some_and(|composition| composition.copies_frames())
    }

    fn show_unseen(&self) {
        // Where what is drawn in a hidden window is kept, it is drawn in hidden, and nothing is done here.
        if self.shown.get() || !cloak::draws_only_on_the_screen(&self.window) {
            return;
        }

        self.shown.set(true);
        self.cloaked.set(cloak::set_cloaked(&self.window, true));
        self.window.set_visible(true);
    }

    fn hide(&self) {
        self.shown.set(false);

        if self.cloaked.replace(false) {
            cloak::set_cloaked(&self.window, false);
        }

        // In the window system's animation of a window that closes: it is hidden before what it shows is let go of.
        self.window.set_visible(false);
    }

    fn can_hide(&self) -> bool {
        !self.wayland
    }

    fn hands_all_frames_over(&self) -> bool {
        self.wayland
    }

    fn hands_frames_over(&self) -> bool {
        let live_resize = self
            .live_resize
            .as_ref()
            .is_some_and(|resize| resize.active());
        let copied = self.in_modal_resize()
            && self
                .composition
                .as_ref()
                .is_some_and(|composition| composition.takes_frames());

        live_resize || copied
    }

    fn frames_in_step(&self) -> bool {
        let resizing = self.in_modal_resize();

        // Asked at each turn and for each frame: the composition learns here when a resize ends.
        if let Some(composition) = &self.composition {
            composition.set_stepping(resizing);
        }

        resizing
            || live_resize::sync_requested(&self.window)
            || self
                .live_resize
                .as_ref()
                .is_some_and(|resize| resize.active())
    }

    fn has_frame_clock(&self) -> bool {
        self.frame_clock
    }

    fn expect_frame_due(&self) {
        if !self.frame_clock {
            return;
        }

        self.expecting_frame.set(true);

        // The display's clock ticks at its next refresh, and the window is told then.
        if let Some(ticks) = &self.ticks {
            ticks.want();

            return;
        }

        // winit asks the compositor for a frame callback with the next commit of the surface, which the render thread
        // makes with the frame that is posted after this, and delivers the redraw that is asked for only after the
        // callback has come: that redraw is the tick.
        self.window.pre_present_notify();
        self.window.request_redraw();
    }

    fn request_size(&self, size: (f32, f32)) {
        // Asked of the window system in the next callback, where the events that it raises are told.
        if let Some(deferred) = &self.deferred_sizes {
            deferred.borrow_mut().push((self.id, size));

            return;
        }

        let size = LogicalSize::new(f64::from(size.0), f64::from(size.1));

        // The system may do otherwise, and says what it did with a resize event.
        let _ = self.window.request_inner_size(size);
    }

    fn request_fullscreen(&self, fullscreen: bool) {
        // On the display the window is on, as it is: no video mode is chosen, so no display changes
        // its mode.
        let mode = fullscreen.then_some(Fullscreen::Borderless(None));

        self.window.set_fullscreen(mode);
    }

    fn request_minimize(&self) {
        self.window.set_minimized(true);
    }

    fn request_toggle_maximize(&self) {
        self.window.set_maximized(!self.maximized());
    }

    fn is_maximized(&self) -> bool {
        self.maximized()
    }

    fn request_drag_move(&self) {
        // When server-side drag areas handle moves, WindowServer starts the drag directly.
        if self.drag_areas.is_none() {
            // Refused where the system does not know the press: nothing to do then.
            let _ = self.window.drag_window();
        }
    }

    fn uses_drag_areas(&self) -> bool {
        self.drag_areas.is_some()
    }

    fn set_drag_areas(&self, areas: &[elg_geometry::Rect]) {
        if let Some(drag_areas) = &self.drag_areas {
            drag_areas.borrow_mut().set_areas(areas);
        }
    }

    fn request_drag_resize(&self, edge: ResizeEdge) {
        let _ = self.window.drag_resize_window(resize_direction(edge));
    }

    fn set_cursor(&self, cursor: Cursor) {
        self.window.set_cursor(cursor_icon(cursor));
    }

    fn request_attention(&self, critical: bool) {
        self.window.request_user_attention(Some(if critical {
            winit::window::UserAttentionType::Critical
        } else {
            winit::window::UserAttentionType::Informational
        }));
    }

    fn start_text_input(&self, secure: bool) {
        self.text_input.set(true);
        self.window.set_ime_allowed(true);
        self.window.set_ime_purpose(if secure {
            ImePurpose::Password
        } else {
            ImePurpose::Normal
        });
    }

    fn stop_text_input(&self) {
        self.text_input.set(false);
        self.window.set_ime_allowed(false);
    }

    fn set_text_input_area(&self, area: (f32, f32, f32, f32), cursor: f32) {
        // winit takes the place of the cursor itself, which is where the system puts what it shows.
        self.window.set_ime_cursor_area(
            LogicalPosition::new(f64::from(area.0 + cursor), f64::from(area.1)),
            LogicalSize::new(1.0, f64::from(area.3)),
        );
    }

    fn title_bar_double_click(&self) -> crate::controls::DoubleClick {
        system_controls::double_click()
    }

    fn system_controls_frame(&self) -> elg_geometry::Rect {
        self.controls.as_ref().map_or_else(
            elg_geometry::Rect::default,
            system_controls::SystemControls::frame,
        )
    }

    fn focus(&self) {
        if self.popup_parent.is_some() || self.popup.is_some() {
            return;
        }

        if self.window.is_minimized().unwrap_or(false) {
            self.window.set_minimized(false);
        }

        self.window.focus_window();
    }

    fn request_close(&self) {
        // winit has no call for this: the program is told, as it is when the user asks.
        self.closes.borrow_mut().push(self.id);
    }

    fn handles(&self) -> Result<Handles, Error> {
        let display = self
            .window
            .display_handle()
            .map_err(|e| Error::gpu(format!("the window has no display handle: {e}")))?;
        let window = self
            .window
            .window_handle()
            .map_err(|e| Error::gpu(format!("the window has no window handle: {e}")))?;

        Ok(Handles {
            display: display.as_raw(),
            window: window.as_raw(),
            surface: self.surface.clone(),
            step: self
                .composition
                .as_ref()
                .map(|composition| composition.step()),
            swapchain: super::presentation::vulkan_swapchain::maker(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn each_cursor_has_a_shape_of_its_own() {
        let all = [
            Cursor::Default,
            Cursor::Pointer,
            Cursor::Text,
            Cursor::Crosshair,
            Cursor::Move,
            Cursor::Wait,
            Cursor::Progress,
            Cursor::ResizeHorizontal,
            Cursor::ResizeVertical,
            Cursor::ResizeNwse,
            Cursor::ResizeNesw,
            Cursor::NotAllowed,
        ];
        let shapes: HashSet<_> = all.iter().map(|cursor| cursor_icon(*cursor)).collect();

        assert_eq!(shapes.len(), all.len());
    }

    #[test]
    fn each_edge_is_resized_in_a_direction_of_its_own() {
        let edges = [
            ResizeEdge::Top,
            ResizeEdge::Bottom,
            ResizeEdge::Left,
            ResizeEdge::Right,
            ResizeEdge::TopLeft,
            ResizeEdge::TopRight,
            ResizeEdge::BottomLeft,
            ResizeEdge::BottomRight,
        ];
        let directions: HashSet<_> = edges
            .iter()
            .map(|edge| format!("{:?}", resize_direction(*edge)))
            .collect();

        assert_eq!(directions.len(), edges.len());
    }
}

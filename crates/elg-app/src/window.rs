//! What an app gives for a window, and what it holds to act on one.

use crate::facts::WindowFacts;
use crate::fullscreen::WindowFullscreen;
use crate::popup::{PopupRequests, WindowPopups};
use crate::text_input::{TextInputRequest, TextInputRequests};
use elg_geometry::{Rect, Size};
use elg_platform::WindowDesc as PlatformWindowDesc;
use elg_platform::{InputEvent, TitleBar, WindowMaterial};
use elg_reactive::{State, without_scope};
use elg_render::display::Scene;
use elg_render::{Callback, WindowPresentation};
use elg_ui::Fonts;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How a window is asked for. Sizes are in points.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowDesc {
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub resizable: bool,
    pub min_size: Option<Size>,
    /// Initial outer-frame position of the window in platform coordinates, when supported by the
    /// windowing system (ignored on Wayland and Web). None lets the system place the window.
    pub position: Option<(i32, i32)>,
    /// Whether to ask once, as the window is made, for it to be fullscreen.
    pub fullscreen: bool,
    pub title_bar: TitleBar,
    /// Whether what is behind the window shows through where the content is clear. Where the system
    /// cannot, the window is opaque.
    pub transparent: bool,
    /// What the system draws behind the content of a window that shows through, where it can.
    pub material: WindowMaterial,
    /// The colour of the window where no view draws, instead of the theme's background, or of
    /// nothing where the window shows through.
    pub background: Option<elg_paint::Color>,
    /// How opaque the whole window is, from 0 to 1: the content and the background are drawn
    /// faded, so that what is behind the window shows through. A window with less than 1 is made
    /// see-through; where the window system composes no alpha, it is drawn over black instead. A
    /// value that is not a number counts as 1, and one outside 0 to 1 is brought into it.
    pub opacity: f32,
    /// With [`TitleBar::Integrated`]: where the controls that the window system draws over the content
    /// go, as the first one's top left corner in points from the top left corner of the content (the
    /// others follow it). None: where the system puts them. Only macOS draws its controls over the
    /// content, so only macOS uses it.
    pub system_controls_position: Option<elg_geometry::Point>,
}

impl Default for WindowDesc {
    fn default() -> Self {
        Self {
            title: "Elegance".into(),
            width: 1280,
            height: 720,
            resizable: true,
            min_size: None,
            position: None,
            fullscreen: false,
            title_bar: TitleBar::System,
            transparent: false,
            material: WindowMaterial::None,
            background: None,
            opacity: 1.0,
            system_controls_position: None,
        }
    }
}

impl WindowDesc {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Where the controls that the window system draws over the content go, with
    /// [`TitleBar::Integrated`]: the first one's top left corner, in points from the top left corner of
    /// the content.
    pub fn system_controls_position(mut self, x: f32, y: f32) -> Self {
        self.system_controls_position = Some(elg_geometry::Point::new(x, y));

        self
    }

    /// How opaque the whole window is, from 0 to 1.
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;

        self
    }

    /// The colour of the window where no view draws.
    pub fn background(mut self, color: elg_paint::Color) -> Self {
        self.background = Some(color);

        self
    }

    pub fn size(mut self, width: i32, height: i32) -> Self {
        self.width = width;
        self.height = height;

        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;

        self
    }

    /// What the frame of the window is: with `Hidden` the app draws it, and makes its own controls.
    pub fn title_bar(mut self, title_bar: impl Into<TitleBar>) -> Self {
        let title_bar = title_bar.into();

        self.title_bar = title_bar;

        self
    }

    /// Lets what is behind the window show through where the content is clear.
    pub fn transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;

        self
    }

    /// What the system draws behind the content of a window that shows through.
    pub fn material(mut self, material: impl Into<WindowMaterial>) -> Self {
        let material = material.into();

        self.material = material;

        self
    }

    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = Some(Size::new(width, height));

        self
    }

    /// Sets the initial outer-frame position of the window in platform coordinates (ignored on
    /// Wayland and Web).
    pub fn position(mut self, x: i32, y: i32) -> Self {
        self.position = Some((x, y));

        self
    }

    /// Asks, once, as the window is made, for it to be fullscreen. Nothing else is done for it:
    /// [`WindowHandle::is_fullscreen`] is false until the platform says the window is.
    pub fn fullscreen(mut self, fullscreen: bool) -> Self {
        self.fullscreen = fullscreen;

        self
    }

    /// Whether the window is drawn faded: its opacity is a number below 1.
    pub(crate) fn fades(&self) -> bool {
        opacity_of(self.opacity) < 1.0
    }

    /// What the platform is asked for.
    pub(crate) fn for_platform(&self) -> PlatformWindowDesc {
        PlatformWindowDesc {
            title: self.title.clone(),
            size: (self.width.max(1) as f32, self.height.max(1) as f32),
            min_size: self.min_size.and_then(|size| {
                (size.width.is_finite() && size.height.is_finite())
                    .then(|| (size.width.max(0.0), size.height.max(0.0)))
            }),
            position: self.position,
            resizable: self.resizable,
            fullscreen: self.fullscreen,
            popup: None,
            title_bar: self.title_bar,
            transparent: self.transparent || self.fades(),
            material: self.material,
            system_controls_position: self.system_controls_position.and_then(|position| {
                (position.x.is_finite() && position.y.is_finite())
                    .then_some((position.x, position.y))
            }),
        }
    }
}

/// What a window asks of its content for one frame.
#[derive(Debug, Clone)]
pub struct FrameRequest {
    /// The window the frame is for.
    pub window: WindowHandle,
    /// The size of the content in points.
    pub size: Size,
    /// Pixels to a point.
    pub scale: f32,
    /// The size of the content in pixels, which is the window's own.
    pub pixel_size: (u32, u32),
    /// The time of the frame, in seconds, as animations see it.
    pub time: f64,
    /// The fonts of the app, if it has been given any.
    pub fonts: Option<Fonts>,
    /// Whether the window is drawn with fewer effects, as on a CPU adapter.
    pub fewer_effects: bool,
    /// Whether the system is set to its dark colour scheme, where it says (content that follows the
    /// system is drawn in it).
    pub dark_mode: Option<bool>,
    /// The largest side of an image that the device takes, once there is a device.
    pub max_texture_side: Option<u32>,
    /// Whether the window shows what is behind it where nothing is drawn: it was asked to be
    /// transparent, or it is a popup. Content that draws its own background draws none then, so that
    /// what is behind the window shows. A window that is only faded is not: it has its background.
    pub see_through: bool,
    /// The colour the window was asked to have where no view draws, if it was.
    pub background: Option<elg_paint::Color>,
    /// How opaque the whole window is, from 0 to 1. Content that makes its own scenes draws them
    /// with [`faded`]; a [`ViewContent`](crate::ViewContent) does.
    pub opacity: f32,
}

/// What content gives for a frame.
pub struct Built {
    pub scene: Scene,
    /// Whether another frame is wanted at once, because something animates.
    pub animating: bool,
}

/// What a window shows. This stands in for a view tree until there is one: the app builds a scene for
/// each frame the window needs.
pub trait WindowContent {
    /// Builds the scene of a frame, which is asked for when the window is made, when it changes size
    /// or scale or needs showing again, when [`WindowHandle::request_frame`] asks, and while the last
    /// frame said it animates.
    fn build(&mut self, request: &FrameRequest) -> Built;

    /// Takes what the user did with the window, in the order it was done and before the frame of
    /// the turn is built. Returns whether the window needs a new frame because of it. It is called
    /// as an event handler: an error in it is handled as the app's error handler says, and the events
    /// that follow still come. What it does to state that effects read is seen by them when it has
    /// returned.
    fn input(&mut self, _window: &WindowHandle, _event: &InputEvent) -> bool {
        false
    }

    /// Called each turn once effects have run, before the frames of the turn are made: what
    /// became disabled lets go, what moved is looked at again, and what was waiting for its time
    /// is done. Returns whether the window needs a new frame because of it. Called as an event
    /// handler, like [`input`](Self::input).
    fn update(&mut self, _window: &WindowHandle) -> bool {
        false
    }

    /// When [`update`](Self::update) has something to do that nothing else will wake the app for,
    /// on the clock of [`elg_core::seconds_now`].
    fn next_deadline(&self) -> Option<f64> {
        None
    }

    /// How big the content wants to be, in points, when the room it has is `limit` across and
    /// high: for a window that is made to fit its content, as a popup is. None where the content
    /// does not say.
    fn natural_size(
        &mut self,
        _fonts: Option<elg_ui::Fonts>,
        _window: &WindowHandle,
        _limit: Option<elg_geometry::Size>,
    ) -> Option<elg_geometry::Size> {
        None
    }

    /// The sheet or alert that opened in the window since `since` ([`elg_ui::FloatingLayer::sheet_since`]). What
    /// floated near the window in a window of its own is behind it, and is shown in this window until it has gone.
    fn sheet_since(&self, _since: u64) -> Option<elg_ui::SheetInFront> {
        None
    }

    /// What this window shows of what floats near it, from the next frame on ([`elg_ui::FloatingLayer::set_inlays`]).
    fn set_inlays(&mut self, _inlays: Vec<elg_ui::Inlay>) {}

    /// For content that floats: a sheet opened in front of it, or the last one closed. In between nothing that the
    /// user does is for it. Called as an event handler, like [`input`](Self::input).
    fn set_covered(&mut self, _covered: bool) {}

    /// Whether pressing at `point` (in points) moves the window: a view there is a drag area.
    fn drags_window_at(&self, _point: elg_geometry::Point) -> bool {
        false
    }

    /// Disjoint rectangles in window points where pressing moves the window.
    fn drag_areas(&self) -> Vec<elg_geometry::Rect> {
        Vec::new()
    }

    /// The shape of the mouse pointer that the content wants where it is now, or none while the
    /// pointer is not over the window. Asked once each turn, after the frames are made.
    fn cursor(&self) -> Option<elg_platform::Cursor> {
        None
    }

    /// The tree of the window, for the inspector to show: none where the content is not made of a
    /// tree of views.
    fn inspected(&self) -> Option<elg_ui::InspectedTree> {
        None
    }

    /// Whether the content replaced its view tree (e.g. on hot reload) since the last check, so an
    /// open inspector can reattach to the new tree.
    fn take_remounted(&mut self) -> bool {
        false
    }

    /// The tree that a screen reader is told of the window, which has `title` and is `size` points
    /// across and high: none where the content has nothing to tell.
    fn accessibility(
        &mut self,
        _title: &str,
        _size: (f32, f32),
    ) -> Option<elg_platform::AccessSnapshot> {
        None
    }

    /// Does what a screen reader asked of a node of the tree that was last given. Returns whether
    /// anything was done. Called as an event handler, like [`input`](Self::input).
    fn perform_accessibility(
        &mut self,
        _target: u64,
        _action: &elg_platform::AccessibilityAction,
    ) -> bool {
        false
    }

    /// Gives the content the menu bar of the app and a way to end the run, before the window opens: to draw in its
    /// window where `drawn` (the system shows no menus), and to hear the shortcuts of its items. Content that does
    /// either takes it.
    fn attach_menu_bar(&mut self, _bar: &elg_ui::MenuBar, _app: &crate::AppHandle, _drawn: bool) {}

    /// Gives the content what the app does with the events of its windows ([`App::on_key`](crate::App::on_key) and the
    /// like), before the window opens. Content that is made of views puts it around them.
    fn attach_events(&mut self, _events: &crate::AppEvents) {}

    /// Who took the last key: a view, a shortcut or the app itself.
    fn key_taken(&self) -> elg_ui::KeyTaken {
        elg_ui::KeyTaken::ByView
    }

    /// Does what the items chosen in the menus that the system shows ask of this window, which they were chosen in:
    /// the keys of editing, for the view with focus, and minimizing, zooming and closing it. Whether a frame is
    /// wanted.
    fn serve_menu_requests(
        &mut self,
        _window: &WindowHandle,
        _requests: Vec<elg_ui::MenuRequest>,
    ) -> bool {
        false
    }

    /// Whether something changed that a frame has to show, since this was last asked. It is asked
    /// at the start of each turn and again before the frames of the turn are made, so a change that
    /// state makes by itself, with no call to [`WindowHandle::request_frame`], still gets a frame.
    /// Asking clears it.
    fn changed(&mut self) -> bool {
        false
    }
}

type CloseCallback = Box<dyn FnOnce()>;

/// The state of one window that the app and the loop share. It belongs to the UI thread.
pub(crate) struct WindowState {
    pub presentation: RefCell<WindowPresentation>,
    /// Set to have the window drawn again.
    pub frame_requested: Cell<bool>,
    /// Set to have the window closed, as the user would.
    pub close_requested: Cell<bool>,
    /// Set to have it closed without asking the app, which agreed.
    pub close_agreed: Cell<bool>,
    /// Whether the window is open (or queued to open). Tracked so views and effects react when it
    /// closes.
    pub open: State<bool>,
    /// Callbacks run once on the UI thread when the window closes.
    pub on_close: RefCell<Vec<CloseCallback>>,
    pub fullscreen: WindowFullscreen,
    /// What views read of the window: whether it is maximized and active, and its title bar.
    pub facts: WindowFacts,
    /// What the window was asked to do that its title bar does, until the platform is given it.
    pub chrome: RefCell<Vec<ChromeRequest>>,
    /// The title the app asked for, until the platform is given it.
    pub title: RefCell<Option<String>>,
    /// What its views asked of the host of popups.
    pub popups: PopupRequests,
    pub text_input: TextInputRequests,
    /// The system clipboard, where there is one.
    pub clipboard: RefCell<Option<Rc<dyn elg_platform::Clipboard>>>,
}

impl Drop for WindowState {
    fn drop(&mut self) {
        self.open.dispose();
    }
}

impl WindowState {
    pub(crate) fn new(
        title_bar: TitleBar,
        open: bool,
        clipboard: Option<Rc<dyn elg_platform::Clipboard>>,
    ) -> Self {
        Self {
            presentation: RefCell::default(),
            frame_requested: Cell::new(false),
            close_requested: Cell::new(false),
            close_agreed: Cell::new(false),
            open: without_scope(|| State::new(open)),
            on_close: RefCell::default(),
            fullscreen: WindowFullscreen::new(),
            facts: WindowFacts::new(title_bar),
            chrome: RefCell::default(),
            title: RefCell::default(),
            popups: PopupRequests::default(),
            text_input: TextInputRequests::default(),
            clipboard: RefCell::new(clipboard),
        }
    }

    pub(crate) fn mark_closed(&self) {
        self.open.set(false);
        self.fullscreen.gone();
        self.facts.gone();
    }

    pub(crate) fn take_close_callbacks(&self) -> Vec<CloseCallback> {
        std::mem::take(&mut *self.on_close.borrow_mut())
    }
}

/// What the title bar or window manager of a window does, which an app can ask of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChromeRequest {
    Minimize,
    ToggleMaximize,
    Focus,
}

/// A window an app can act on. It is cheap to copy, belongs to the UI thread, and does nothing once
/// the window is gone or the app is not running.
#[derive(Clone)]
pub struct WindowHandle {
    state: Option<Rc<WindowState>>,
}

impl std::fmt::Debug for WindowHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_none() {
            "WindowHandle(none)"
        } else {
            "WindowHandle"
        })
    }
}

impl Default for WindowHandle {
    fn default() -> Self {
        Self::none()
    }
}

impl PartialEq for WindowHandle {
    fn eq(&self, other: &Self) -> bool {
        match (&self.state, &other.state) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl WindowHandle {
    /// A handle to no window, on which everything does nothing.
    pub fn none() -> Self {
        Self { state: None }
    }

    /// What the views of the window ask for windows of their own through, where the platform has
    /// them.
    pub(crate) fn popup_host(&self) -> Option<Rc<dyn elg_ui::PopupHost>> {
        let state = self.state.as_ref()?;

        state
            .popups
            .supported()
            .then(|| Rc::new(WindowPopups(Rc::downgrade(state))) as Rc<dyn elg_ui::PopupHost>)
    }

    pub(crate) fn of(state: Rc<WindowState>) -> Self {
        Self { state: Some(state) }
    }

    pub fn is_none(&self) -> bool {
        self.state.is_none()
    }

    /// Sets the title of the window: the name in its title bar, in the list of windows and, on the web,
    /// in the tab of the page. A window is made with the title of its [`WindowDesc`].
    pub fn set_title(&self, title: impl Into<String>) {
        if let Some(state) = &self.state {
            *state.title.borrow_mut() = Some(title.into());
        }
    }

    /// Asks for the window to be drawn again.
    pub fn request_frame(&self) {
        if let Some(state) = &self.state {
            state.frame_requested.set(true);
        }
    }

    /// Closes the window, as the user does: [`App::on_close_request`](crate::App::on_close_request) is asked first.
    /// The app quits when its last window closes.
    pub fn close(&self) {
        if let Some(state) = &self.state {
            state.close_requested.set(true);
        }
    }

    pub(crate) fn close_unasked(&self) {
        if let Some(state) = &self.state {
            state.close_agreed.set(true);
        }
    }

    /// Whether the window is currently open (including while queued to open on the next turn).
    /// False for a handle to no window or a window that has closed. Effects and computed values
    /// that read it run again when the window closes.
    pub fn is_open(&self) -> bool {
        self.state.as_ref().is_some_and(|state| state.open.get())
    }

    /// Brings the window to the front and requests keyboard focus, unminimizing it first where
    /// supported. On Wayland (and other systems that restrict focus stealing) this may be ignored.
    pub fn focus(&self) {
        self.ask_open(|state| state.chrome.borrow_mut().push(ChromeRequest::Focus));
    }

    /// Registers a callback invoked once on the UI thread when this window closes. Does nothing
    /// for a handle to no window or a window that has already closed.
    pub fn on_close(&self, callback: impl FnOnce() + 'static) {
        if let Some(state) = &self.state
            && state.open.peek()
        {
            state.on_close.borrow_mut().push(Box::new(callback));
        }
    }

    /// Whether the window is fullscreen, as the platform last reported, whoever changed it: this
    /// app, the user or the system. False until the platform reports that it is, so also for a
    /// window made fullscreen by its description, and for a handle to no window or to a window that
    /// has closed. Effects and computed values that read it run again when it changes.
    pub fn is_fullscreen(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state.fullscreen.read())
    }

    /// Where the controls that the window system draws over the content of the window are, in points
    /// from its top left corner, for views to leave room for them: with [`TitleBar::Integrated`] on
    /// macOS the traffic lights, where the window was asked to have them or where the system puts
    /// them. Empty where the system draws none over the content (with its own title bar they are the
    /// title bar's, and elsewhere an integrated title bar has the app's own, see `WindowControls`), and
    /// while the window is fullscreen. A read that effects and computed values depend on: it is
    /// looked at again each turn of the app.
    pub fn system_controls_frame(&self) -> elg_geometry::Rect {
        self.state
            .as_ref()
            .map_or_else(elg_geometry::Rect::default, |state| state.facts.controls())
    }

    /// Whether the window is maximized, as the platform reports it. False for a handle to no window
    /// or to one that has closed. Effects and computed values that read it run again when it
    /// changes.
    pub fn is_maximized(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state.facts.maximized())
    }

    /// Whether the window has the keyboard focus: it is the one of the app that is in front. A
    /// tracked read, like [`is_maximized`](Self::is_maximized).
    pub fn is_active(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state.facts.active())
    }

    /// Whether files from outside the app are currently being dragged over this window. False for
    /// a handle to no window or a window that has closed. Effects and computed values that read it
    /// run again when files enter, leave, are cancelled, or are dropped.
    pub fn is_dragging_files(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state.facts.dragging_files())
    }

    /// What the frame of the window is, as the window was asked for.
    pub fn title_bar(&self) -> TitleBar {
        self.state
            .as_ref()
            .map_or(TitleBar::System, |state| state.facts.title_bar())
    }

    /// Information about the display monitor this window is currently on, if known.
    ///
    /// None for a handle to no window or a window that has closed. Effects and computed values that
    /// read it run again when the window moves to another display or its scale changes.
    pub fn current_monitor(&self) -> Option<elg_platform::MonitorInfo> {
        self.state
            .as_ref()
            .and_then(|state| state.facts.current_monitor())
    }

    /// Asks for the window to be fullscreen: the whole of the display it is on, without the
    /// decorations of a window and without changing the display's mode. It does not wait, and does
    /// not fail when the platform refuses: [`is_fullscreen`](Self::is_fullscreen) says how it went.
    /// It is passed to the platform whatever that says, so a refused request can be made again.
    pub fn enter_fullscreen(&self) {
        self.ask_open(|state| state.fullscreen.request(true));
    }

    /// Asks for the window to leave fullscreen. The size and the position it has then are the
    /// platform's to give.
    pub fn leave_fullscreen(&self) {
        self.ask_open(|state| state.fullscreen.request(false));
    }

    /// Asks for the opposite of the request that is still waiting for an answer, or if there is none
    /// of what [`is_fullscreen`](Self::is_fullscreen) says.
    pub fn toggle_fullscreen(&self) {
        self.ask_open(|state| state.fullscreen.toggle());
    }

    /// Asks for the window to be minimized, as the button of its title bar does. Where the window
    /// system has no such thing nothing happens.
    pub fn minimize(&self) {
        self.ask_open(|state| state.chrome.borrow_mut().push(ChromeRequest::Minimize));
    }

    /// Asks for the window to be maximized, or to be as it was if it is: what the zoom button of a
    /// title bar does.
    pub fn toggle_maximized(&self) {
        self.ask_open(|state| {
            state
                .chrome
                .borrow_mut()
                .push(ChromeRequest::ToggleMaximize)
        });
    }

    /// Starts text input in the window: the text the user types, and what the input method is
    /// composing, come as [`InputEvent::TextCommit`] and [`InputEvent::TextComposition`]. `secure`:
    /// what is typed is not to be learned by the system, as for a password. Does nothing for a
    /// window that has closed.
    pub fn start_text_input(&self, secure: bool) {
        self.ask_text_input(TextInputRequest::Start { secure });
    }

    /// Stops what [`start_text_input`](Self::start_text_input) started.
    pub fn stop_text_input(&self) {
        self.ask_text_input(TextInputRequest::Stop);
    }

    /// Says where text is being put, as a rectangle in points of the window's content and where the
    /// cursor is across it, for the system to show what it has for the input next to it.
    pub fn set_text_input_area(&self, area: Rect, cursor: f32) {
        let area = (area.x, area.y, area.width, area.height);

        self.ask_text_input(TextInputRequest::Area { area, cursor });
    }

    /// Puts `text` on the system clipboard. Does nothing for a window that has closed; if the
    /// platform cannot, a warning is logged.
    pub fn set_clipboard_text(&self, text: &str) {
        let Some(clipboard) = self.clipboard() else {
            return;
        };

        if let Err(error) = clipboard.set_text(text) {
            elg_core::log_warning(&format!("could not copy to the clipboard: {error}"));
        }
    }

    /// The text on the system clipboard. None for a window that has closed, where there is no
    /// clipboard or no text on it, or when the platform cannot read it, which logs a warning.
    pub fn clipboard_text(&self) -> Option<String> {
        match self.clipboard()?.text() {
            Ok(text) => text,
            Err(error) => {
                elg_core::log_warning(&format!("could not read the clipboard: {error}"));

                None
            }
        }
    }

    /// Puts `html` on the system clipboard, optionally alongside a plain-text fallback `alt_text`.
    /// Does nothing for a window that has closed; logs a warning if unsupported or if writing fails.
    pub fn set_clipboard_html(&self, html: &str, alt_text: Option<&str>) {
        let Some(clipboard) = self.clipboard() else {
            return;
        };

        if let Err(error) = clipboard.set_html(html, alt_text) {
            elg_core::log_warning(&format!("could not copy HTML to the clipboard: {error}"));
        }
    }

    /// The HTML fragment on the system clipboard, if any.
    pub fn clipboard_html(&self) -> Option<String> {
        match self.clipboard()?.html() {
            Ok(html) => html,
            Err(error) => {
                elg_core::log_warning(&format!("could not read HTML from the clipboard: {error}"));

                None
            }
        }
    }

    /// Puts an RGBA `image` on the system clipboard. Does nothing for a window that has closed;
    /// logs a warning if unsupported or if writing fails.
    pub fn set_clipboard_image(&self, image: &elg_platform::ClipboardImage) {
        let Some(clipboard) = self.clipboard() else {
            return;
        };

        if let Err(error) = clipboard.set_image(image) {
            elg_core::log_warning(&format!("could not copy image to the clipboard: {error}"));
        }
    }

    /// The RGBA image on the system clipboard, if any.
    pub fn clipboard_image(&self) -> Option<elg_platform::ClipboardImage> {
        match self.clipboard()?.image() {
            Ok(image) => image,
            Err(error) => {
                elg_core::log_warning(&format!("could not read image from the clipboard: {error}"));

                None
            }
        }
    }

    /// Puts a list of file `paths` on the system clipboard. Does nothing for a window that has
    /// closed; logs a warning if unsupported or if writing fails.
    pub fn set_clipboard_files(&self, paths: &[std::path::PathBuf]) {
        let Some(clipboard) = self.clipboard() else {
            return;
        };

        if let Err(error) = clipboard.set_files(paths) {
            elg_core::log_warning(&format!("could not copy files to the clipboard: {error}"));
        }
    }

    /// The list of file paths on the system clipboard, if any.
    pub fn clipboard_files(&self) -> Option<Vec<std::path::PathBuf>> {
        match self.clipboard()?.files() {
            Ok(files) => files,
            Err(error) => {
                elg_core::log_warning(&format!("could not read files from the clipboard: {error}"));

                None
            }
        }
    }

    /// Clears the system clipboard. Does nothing for a window that has closed.
    pub fn clear_clipboard(&self) {
        let Some(clipboard) = self.clipboard() else {
            return;
        };

        if let Err(error) = clipboard.clear() {
            elg_core::log_warning(&format!("could not clear the clipboard: {error}"));
        }
    }

    fn clipboard(&self) -> Option<Rc<dyn elg_platform::Clipboard>> {
        let state = self.state.as_ref().filter(|state| state.open.peek())?;

        state.clipboard.borrow().clone()
    }

    fn ask_text_input(&self, request: TextInputRequest) {
        if let Some(state) = &self.state
            && state.open.peek()
        {
            state.text_input.push(request);
        }
    }

    fn ask_open(&self, ask: impl FnOnce(&WindowState)) {
        if let Some(state) = &self.state
            && state.open.peek()
        {
            ask(state);
        }
    }

    /// Asks to be told whether the window's frame was presented: `callback` is called once, on the
    /// UI thread, between events and never inside this call, with true if it was and false if the
    /// window was hidden or minimized or closed before the result was known. The frame it is about is
    /// the one the asking turn posts, or the next one when the turn leaves changes for a frame, or
    /// else the last one drawn.
    ///
    /// No platform reports that a frame is on the screen yet: true means it was submitted for
    /// presentation. Callbacks of a window that is still open when the app stops, of a window that
    /// has closed, and of a handle to no window, are dropped without being called.
    pub fn on_presented(&self, callback: impl FnOnce(bool) + 'static) {
        let Some(state) = &self.state else {
            return;
        };

        let callback: Callback = Box::new(callback);

        state.presentation.borrow_mut().ask(callback);
    }
}

/// An opacity as a number from 0 to 1: one that is not a number is 1.
pub(crate) fn opacity_of(opacity: f32) -> f32 {
    if opacity.is_nan() {
        1.0
    } else {
        opacity.clamp(0.0, 1.0)
    }
}

/// The scene drawn at `opacity`, as a window that is not opaque is: cleared to nothing, with the
/// background and the commands in one layer that is faded. An opacity of 1 changes nothing.
pub fn faded(scene: Scene, opacity: f32) -> Scene {
    let opacity = opacity_of(opacity);

    if opacity >= 1.0 {
        return scene;
    }

    let bounds = elg_geometry::Rect::new(0.0, 0.0, scene.size.width, scene.size.height);
    let mut children = Vec::with_capacity(scene.commands.len() + 1);

    if scene.background.a > 0.0 {
        children.push(elg_render::display::Command::Rect(
            elg_render::display::RectCommand {
                rect: bounds,
                radii: elg_geometry::CornerRadii::default(),
                fill: elg_paint::ShapeStyle::Color(scene.background),
                border: elg_paint::Color::CLEAR,
                border_width: 0.0,
            },
        ));
    }

    children.extend(scene.commands);

    Scene {
        size: scene.size,
        scale: scene.scale,
        background: elg_paint::Color::CLEAR,
        commands: vec![elg_render::display::Command::Layer(Box::new(
            elg_render::display::Layer {
                bounds,
                opacity,
                shadow: None,
                inner_shadow: None,
                blur: 0.0,
                blur_opaque: false,
                color_matrix: None,
                blend: elg_paint::BlendMode::Normal,
                transform: None,
                mask: None,
                children,
            },
        ))],
    }
}

#[cfg(test)]
mod opacity_tests {
    use super::*;
    use elg_geometry::Size;
    use elg_render::display::Command;

    fn scene(background: elg_paint::Color) -> Scene {
        Scene {
            size: Size::new(100.0, 50.0),
            scale: 1.0,
            background,
            commands: Vec::new(),
        }
    }

    #[test]
    fn a_window_with_an_opacity_below_1_is_asked_of_the_platform_as_see_through() {
        assert!(!WindowDesc::new("a").for_platform().transparent);
        assert!(WindowDesc::new("a").opacity(0.5).for_platform().transparent);
        assert!(
            !WindowDesc::new("a")
                .opacity(f32::NAN)
                .for_platform()
                .transparent
        );
        assert!(!WindowDesc::new("a").opacity(2.0).for_platform().transparent);
    }

    #[test]
    fn an_opaque_window_is_drawn_as_it_is() {
        let drawn = faded(scene(elg_paint::Color::WHITE), 1.0);

        assert_eq!(drawn.background, elg_paint::Color::WHITE);
        assert!(drawn.commands.is_empty());
    }

    #[test]
    fn a_window_that_is_not_opaque_is_cleared_to_nothing_and_drawn_in_a_faded_layer() {
        let drawn = faded(scene(elg_paint::Color::WHITE), 0.25);

        assert_eq!(drawn.background, elg_paint::Color::CLEAR);

        let [Command::Layer(layer)] = &drawn.commands[..] else {
            panic!("one layer: {:?}", drawn.commands);
        };

        assert_eq!(layer.opacity, 0.25);
        assert_eq!(layer.bounds, elg_geometry::Rect::new(0.0, 0.0, 100.0, 50.0));

        // The background is drawn in the layer, over the whole window.
        let [Command::Rect(rect)] = &layer.children[..] else {
            panic!("the background: {:?}", layer.children);
        };

        assert_eq!(rect.rect, layer.bounds);
        assert_eq!(
            rect.fill,
            elg_paint::ShapeStyle::Color(elg_paint::Color::WHITE)
        );
    }

    #[test]
    fn a_clear_background_draws_no_rectangle_and_an_opacity_is_a_number_from_0_to_1() {
        let drawn = faded(scene(elg_paint::Color::CLEAR), 2.0);

        assert!(drawn.commands.is_empty(), "above 1 is opaque");

        let drawn = faded(scene(elg_paint::Color::CLEAR), f32::NAN);

        assert!(drawn.commands.is_empty(), "not a number is opaque");

        let drawn = faded(scene(elg_paint::Color::CLEAR), -1.0);
        let [Command::Layer(layer)] = &drawn.commands[..] else {
            panic!("one layer");
        };

        assert_eq!(layer.opacity, 0.0);
        assert!(layer.children.is_empty());
    }
}

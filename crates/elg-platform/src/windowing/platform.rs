//! [`WinitPlatform`]: the desktop [`Platform`] implementation backed by winit.

use super::chrome::{a11y_prefs, color_scheme};
use super::clipboard::WinitClipboard;
use super::handler::{Handler, Shared, display_clock};
use super::menus as native_menus;
use super::monitors;
use super::popups::{self as popup_window, wayland as wayland_popups, x11 as compositor};
use super::presentation::live_resize;
use super::window::WinitWindow;
use super::{MADE, Made, Wake, access, main_thread};
use crate::{Clipboard, Event, MonitorInfo, Platform, Waker, Window, WindowDesc, WindowId};
use elg_core::{Error, ErrorKind};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::{EventLoop, EventLoopProxy};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};

/// How long a window gets to be made in. The window system may need turns of the loop before it
/// serves the request.
const TIME_TO_MAKE_A_WINDOW: Duration = Duration::from_secs(5);

/// The window an event is about, if it is about one.
fn event_window(event: &Event) -> Option<WindowId> {
    match event {
        Event::Quit | Event::Wake | Event::OpenUrls(_) | Event::OpenFiles(_) => None,
        Event::Exposed(window)
        | Event::FrameDue(window)
        | Event::Moved(window)
        | Event::CloseRequested(window)
        | Event::Resized { window, .. }
        | Event::ScaleChanged { window, .. }
        | Event::FocusChanged { window, .. }
        | Event::VisibilityChanged { window, .. }
        | Event::DarkModeChanged { window, .. }
        | Event::ReducedMotionChanged { window, .. }
        | Event::TextScaleChanged { window, .. }
        | Event::SafeAreaInsetsChanged { window, .. }
        | Event::FullscreenChanged { window, .. }
        | Event::MaximizedChanged { window, .. }
        | Event::Input { window, .. }
        | Event::AccessibilityRequested(window)
        | Event::AccessibilityEnded(window)
        | Event::AccessRequested { window, .. }
        | Event::MenuChosen { window, .. } => Some(*window),
    }
}

/// The platform: one event loop, and the windows made in it.
pub struct WinitPlatform {
    // The windows are dropped before the loop they were made in, and the claim on the process's
    // one event loop is let go of last.
    /// The windows this platform has been given, which it lends out as `&dyn Window`: the handler has
    /// clones of the same ones.
    pub(super) windows: HashMap<WindowId, Rc<WinitWindow>>,
    pub(super) shared: Rc<Shared>,
    /// The loop that is pumped; none for the platform of a program that the loop runs (`hosted`).
    event_loop: Option<EventLoop<Wake>>,
    proxy: EventLoopProxy<Wake>,
    next_id: u32,
    /// Made when it is first asked for.
    clipboard: Option<Rc<WinitClipboard>>,
    /// What the display is, asked when the loop was made.
    display: DisplayFacts,
    pub(super) _made: Rc<Made>,
}

/// What the loop says of the display, asked once when it is made: a loop that runs the program cannot be
/// asked later, and the answers do not change.
#[derive(Debug, Clone, Copy)]
struct DisplayFacts {
    wayland: bool,
    /// Wayland popups can be windows of their own: the compositor has `xdg_wm_base` 3 or later and
    /// `ELG_POPUP_WINDOWS` does not say no.
    wayland_popups: bool,
}

impl DisplayFacts {
    fn of(event_loop: &EventLoop<Wake>) -> Self {
        Self {
            wayland: wayland_popups::is_wayland(event_loop),
            wayland_popups: wayland_popups::allowed(event_loop),
        }
    }
}

impl WinitPlatform {
    /// Makes the platform. There is one to a process: a second fails while the first exists.
    pub fn new() -> Result<Self, Error> {
        let (event_loop, mut platform) = Self::make()?;

        platform.event_loop = Some(event_loop);
        platform.shared.pumped.set(true);

        Ok(platform)
    }

    /// Makes the platform and its loop, which belong to one claim of the process's one loop. The
    /// platform has no loop yet: it is pumped if it is given one, and hosted if it is not.
    pub(super) fn make() -> Result<(EventLoop<Wake>, Self), Error> {
        // winit panics for a loop made on another thread: it is refused before it is asked, as the misuse that it is.
        if !main_thread::is_main_thread() {
            return Err(Error::new(
                ErrorKind::Usage,
                "App::run() must be called on the process's main thread",
            ));
        }

        if MADE.swap(true, Ordering::SeqCst) {
            return Err(Error::gpu("a platform already exists in this process"));
        }

        // Held from here, so that the claim is let go of if building the loop fails or panics, as
        // winit does where it is made on the wrong thread.
        let made = Rc::new(Made);

        let mut builder = EventLoop::<Wake>::with_user_event();

        // The app's menus are made by the platform (native_menus): winit's own, which it puts up as the app starts,
        // would take their place.
        #[cfg(target_os = "macos")]
        winit::platform::macos::EventLoopBuilderExtMacOS::with_default_menu(&mut builder, false);

        let event_loop = builder
            .build()
            .map_err(|error| Error::gpu(format!("could not start the event loop: {error}")))?;

        let proxy = event_loop.create_proxy();
        let display = DisplayFacts::of(&event_loop);
        let chooser = std::sync::Mutex::new(proxy.clone());
        let scheme = std::sync::Mutex::new(proxy.clone());
        let motion_proxy = std::sync::Mutex::new(proxy.clone());
        let scale_proxy = std::sync::Mutex::new(proxy.clone());

        color_scheme::follow(move |dark| {
            if let Ok(proxy) = scheme.lock() {
                let _ = proxy.send_event(Wake::DarkMode(dark));
            }
        });

        a11y_prefs::follow(
            move |reduced| {
                if let Ok(proxy) = motion_proxy.lock() {
                    let _ = proxy.send_event(Wake::ReducedMotion(reduced));
                }
            },
            move |scale| {
                if let Ok(proxy) = scale_proxy.lock() {
                    let _ = proxy.send_event(Wake::TextScale(scale));
                }
            },
        );

        native_menus::set_chooser(Rc::new(move |window, id| {
            if let Ok(proxy) = chooser.lock() {
                let _ = proxy.send_event(Wake::Menu { window, id });
            }
        }));

        #[cfg(target_os = "macos")]
        super::open_events::install(proxy.clone());

        let platform = Self {
            windows: HashMap::new(),
            shared: Rc::new(Shared {
                proxy: Some(proxy.clone()),
                display_clock: display_clock(&proxy, display.wayland),
                ..Shared::default()
            }),
            event_loop: None,
            proxy,
            next_id: 1,
            clipboard: None,
            display,
            _made: made,
        };

        Ok((event_loop, platform))
    }

    /// Turns the requests to close that the program made into events.
    fn collect_closes(&mut self) {
        let closes: Vec<WindowId> = self
            .shared
            .closes
            .borrow_mut()
            .drain(..)
            .filter(|window| self.windows.contains_key(window))
            .collect();

        self.shared
            .events
            .borrow_mut()
            .extend(closes.into_iter().map(Event::CloseRequested));
    }

    /// Lets winit deliver what it has, waiting at most `timeout`.
    fn pump(&mut self, timeout: Option<Duration>) {
        // What the loop that runs the program delivers is already in the queue.
        let Some(event_loop) = self.event_loop.as_mut() else {
            return;
        };

        let mut handler = Handler(self.shared.clone());
        let status = event_loop.pump_app_events(timeout, &mut handler);

        if let PumpStatus::Exit(_) = status {
            self.shared.events.borrow_mut().push_back(Event::Quit);
        }
    }

    /// Where the window is on the screen in pixels, as `(x, y)` of its outer corner, if the window
    /// system says. For tests of what is placed.
    #[doc(hidden)]
    pub fn outer_position_of(&self, window: WindowId) -> Option<(i32, i32)> {
        let at = self.windows.get(&window)?.window.outer_position().ok()?;

        Some((at.x, at.y))
    }

    /// The same for the corner of the part of the window that has content.
    #[doc(hidden)]
    pub fn inner_position_of(&self, window: WindowId) -> Option<(i32, i32)> {
        let at = self.windows.get(&window)?.window.inner_position().ok()?;

        Some((at.x, at.y))
    }

    /// Asks the window system to give the window the keyboard focus, which is what real keys go to on systems that
    /// do not follow the pointer. For tests that make input.
    #[doc(hidden)]
    pub fn focus_window_of(&self, window: WindowId) {
        if let Some(known) = self.windows.get(&window) {
            known.window.focus_window();
        }
    }
}

impl Platform for WinitPlatform {
    fn create_window(&mut self, desc: &WindowDesc) -> Result<WindowId, Error> {
        let id = WindowId(self.next_id);

        self.next_id += 1;

        // The loop runs the program: it is in a callback, which has the loop to make the window with.
        if self.event_loop.is_none() {
            return self.make_hosted(id, desc);
        }

        self.shared.requests.borrow_mut().push((id, desc.clone()));

        let deadline = Instant::now() + TIME_TO_MAKE_A_WINDOW;

        while Instant::now() < deadline {
            self.collect_closes();
            self.pump(Some(Duration::from_millis(5)));

            let made = self.shared.made.borrow_mut().remove(&id);

            if let Some(result) = made {
                return result.map(|window| {
                    self.windows.insert(id, window);

                    id
                });
            }
        }

        self.shared
            .requests
            .borrow_mut()
            .retain(|(request, _)| *request != id);

        Err(Error::gpu("the window system did not make the window"))
    }

    fn destroy_window(&mut self, window: WindowId) {
        self.shared.translator.borrow_mut().forget(window);

        self.windows.remove(&window);

        // End the `RefMut` borrow on `shared.windows` and `shared.by_winit` BEFORE dropping `gone`,
        // because destroying the native OS window synchronously dispatches window-activation events
        // that re-enter `Handler::window_event` and borrow `shared.windows`.
        let gone = self.shared.windows.borrow_mut().remove(&window);
        if let Some(ref gone) = gone {
            self.shared.by_winit.borrow_mut().remove(&gone.window.id());
        }
        drop(gone);

        // What was told of the window and not yet taken is of no use to whoever took it for gone.
        self.shared
            .events
            .borrow_mut()
            .retain(|event| event_window(event) != Some(window));
    }

    fn window(&self, window: WindowId) -> Option<&dyn Window> {
        self.windows.get(&window).map(|w| &**w as &dyn Window)
    }

    fn wait_event(&mut self, timeout: Option<Duration>) -> Option<Event> {
        // The loop that runs the program does the waiting: what it delivered is all there is.
        if self.event_loop.is_none() {
            return self.poll_event();
        }

        let deadline = timeout.map(|timeout| Instant::now() + timeout);

        loop {
            self.collect_closes();

            if let Some(event) = self.shared.events.borrow_mut().pop_front() {
                return Some(event);
            }

            let left = match deadline {
                None => None,
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());

                    if left.is_zero() {
                        return None;
                    }

                    Some(left)
                }
            };

            // Events that mean nothing to Elegance end a turn too, so go round until the time.
            self.pump(left);
        }
    }

    fn poll_event(&mut self) -> Option<Event> {
        self.collect_closes();

        if self.shared.events.borrow().is_empty() {
            self.pump(Some(Duration::ZERO));
        }

        self.shared.events.borrow_mut().pop_front()
    }

    fn update_accessibility(&mut self, window: WindowId, tree: &crate::AccessSnapshot) {
        let Some(known) = self.windows.get(&window) else {
            return;
        };
        let scale = known.window.scale_factor() as f32;

        // Only if a screen reader asked: the tree is made then.
        if let Some(access) = &known.access {
            access
                .borrow_mut()
                .update_if_active(|| access::convert(tree, scale));
        }
    }

    fn commit_shown(&mut self) {
        live_resize::commit_shown();
    }

    fn shows_menus(&self) -> bool {
        native_menus::SHOWN
    }

    fn set_menus(&mut self, window: WindowId, menus: &[crate::MenuEntry]) {
        let Some(known) = self.windows.get(&window) else {
            return;
        };

        native_menus::set(&known.window, window, menus);
        self.shared.menus_of.set(Some(window));
    }

    #[cfg(target_os = "macos")]
    fn ask_before_quitting(&mut self, may_quit: Option<crate::QuitQuery>) {
        super::quitting::ask(may_quit);
    }

    fn waker(&self) -> Waker {
        let proxy = self.proxy.clone();

        std::sync::Arc::new(move || {
            let _ = proxy.send_event(Wake::Plain);
        })
    }

    fn request_accent_color(&self, done: crate::AccentAnswer) {
        crate::request_system_accent_color(done);
    }

    fn clipboard(&mut self) -> Option<Rc<dyn Clipboard>> {
        let clipboard = self
            .clipboard
            .get_or_insert_with(|| Rc::new(WinitClipboard::default()))
            .clone();

        Some(clipboard)
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        if let Some(active) = self.shared.active.get() {
            // SAFETY: `active` is only set for the duration of the active event loop callback on
            // this thread (see `hosted::ActiveScope`).
            let active = unsafe { active.as_ref() };
            let primary = active.primary_monitor();

            return active
                .available_monitors()
                .map(|m| monitors::from_winit(&m, primary.as_ref()))
                .collect();
        }

        if let Some(window) = self.windows.values().next() {
            let primary = window.window.primary_monitor();

            return window
                .window
                .available_monitors()
                .map(|m| monitors::from_winit(&m, primary.as_ref()))
                .collect();
        }

        self.shared.monitors.borrow().clone()
    }

    fn supports_multiple_windows(&self) -> bool {
        true
    }

    fn supports_popups(&self) -> bool {
        // Where a window can be a popup of another (`popup_window`): on Wayland where the compositor can move a
        // popup; on X11 where a compositing manager makes the see-through window of a popup what it is (without one
        // the panels are in the window); and on macOS and Windows. `ELG_POPUP_WINDOWS` says otherwise
        // (`compositor`).
        if self.display.wayland {
            self.display.wayland_popups
        } else {
            popup_window::SUPPORTED && compositor::allows_popup_windows()
        }
    }

    fn set_popup_frame(&self, popup: WindowId, frame: (f32, f32, f32, f32)) {
        let windows = &self.windows;
        let Some(popup_window) = windows.get(&popup) else {
            return;
        };
        let Some(parent) = popup_window
            .popup_parent
            .and_then(|parent| windows.get(&parent))
        else {
            return;
        };

        // A client of Wayland has no position on the screen: the compositor places the popup from the
        // frame, which is in the parent's points already.
        if self.display.wayland {
            wayland_popups::place(&popup_window.window, frame);

            return;
        }

        let Ok(origin) = parent.window.inner_position() else {
            return;
        };
        let (x, y, width, height) = frame;
        let scale = parent.window.scale_factor();
        let own = popup_window.window.scale_factor();

        // Positions are the parent's; the size is rounded up, since a window a fraction narrower
        // than its content cuts it off.
        let position = PhysicalPosition::new(
            origin.x + (f64::from(x) * scale).round() as i32,
            origin.y + (f64::from(y) * scale).round() as i32,
        );
        let size = PhysicalSize::new(
            (f64::from(width) * own - 0.01).ceil().max(1.0) as u32,
            (f64::from(height) * own - 0.01).ceil().max(1.0) as u32,
        );

        let _ = popup_window.window.request_inner_size(size);

        popup_window.window.set_outer_position(position);
    }

    fn usable_area(&self, window: WindowId) -> Option<(f32, f32, f32, f32)> {
        let known = self.windows.get(&window)?;

        if let Some(area) = popup_window::work_area(&known.window) {
            return Some(area);
        }
        let origin = known.window.inner_position().ok()?;
        let monitor = known.window.current_monitor()?;
        let scale = known.window.scale_factor();
        let (at, size) = (monitor.position(), monitor.size());

        // The whole monitor where the system does not say where its panels and docks are.
        Some((
            ((f64::from(at.x) - f64::from(origin.x)) / scale) as f32,
            ((f64::from(at.y) - f64::from(origin.y)) / scale) as f32,
            (f64::from(size.width) / scale) as f32,
            (f64::from(size.height) / scale) as f32,
        ))
    }

    fn can_wait(&self) -> bool {
        // The loop that runs the program waits for it: a turn does not.
        self.event_loop.is_some()
    }
}

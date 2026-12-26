//! A platform that is only data, so an app can be run with no display, and content that counts what
//! it is asked for.
#![allow(dead_code)]

use elg_app::{
    App, Built, FrameRequest, InputEvent, OffscreenBackend, Shown, WindowContent, WindowHandle,
};
use elg_core::Error;
use elg_geometry::{CornerRadii, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_platform::{
    Clipboard, ClipboardImage, Event, Handles, MonitorInfo, Platform, Waker, Window, WindowDesc,
    WindowId,
};
use elg_render::display::{Command, RectCommand, Scene};
use elg_render::gpu::GpuOptions;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Only one app runs in a process at a time, so tests that run one take turns.
static LOOPS: Mutex<()> = Mutex::new(());

pub fn one_at_a_time() -> MutexGuard<'static, ()> {
    LOOPS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the machine has an adapter to run on.
pub fn have_gpu() -> bool {
    match elg_render::gpu::GpuContext::new(GpuOptions::from_env()) {
        Ok(_) => true,
        Err(error) => {
            assert!(
                std::env::var("ELG_GPU_REQUIRED").is_err(),
                "no adapter, and ELG_GPU_REQUIRED is set: {error}"
            );
            eprintln!("skipping: {error}");

            false
        }
    }
}

type Events = Arc<(Mutex<VecDeque<Event>>, Condvar)>;

/// What happened to a window, as the app asked.
#[derive(Default)]
pub struct WindowLog {
    pub shown: Cell<bool>,
    pub shown_count: Cell<u32>,
    /// How many images had been shown in it when it was shown.
    pub images_when_shown: Cell<Option<u64>>,
    /// How many images had been shown in it when it was put on the screen unseen.
    pub images_when_put_up_unseen: Cell<Option<u64>>,
    /// The colours that the window system was told to show where the window has no frame, in order.
    pub backgrounds: RefCell<Vec<elg_paint::Color>>,
    /// Whether the window's first frame is held for the thread of the window to present as it is shown, which a test
    /// says.
    pub hands_first_frame_over: Cell<bool>,
    /// Whether the window system has no way to hide the window, which a test says.
    pub cannot_hide: Cell<bool>,
    /// The requests to be fullscreen or not, as the app made them.
    pub fullscreen_requests: RefCell<Vec<bool>>,
    /// What the title bar was asked to do: minimize or toggle maximize; and the icon, to ask for attention.
    pub chrome_requests: RefCell<Vec<&'static str>>,
    /// Whether the window was made asking to be fullscreen.
    pub made_fullscreen: Cell<bool>,
    /// What the app asked about text input, as text.
    pub text_input: RefCell<Vec<String>>,
    /// The shapes the mouse pointer was given, in order.
    pub cursors: RefCell<Vec<elg_platform::Cursor>>,
    /// What the window was asked to move or resize by with the pointer, as text.
    pub drags: RefCell<Vec<String>>,
    /// Where the controls that the system draws over the content are, which the window reports.
    pub system_controls: Cell<elg_geometry::Rect>,
    /// What the person has set a double press on a title bar to do, which the window reports.
    pub double_click: Cell<elg_platform::controls::DoubleClick>,
    /// Whether the system is set to its dark scheme, which the window reports, where it says.
    pub dark_mode: Cell<Option<bool>>,
    /// Whether the system prefers reduced motion, which the window reports.
    pub reduced_motion: Cell<bool>,
    /// The system's dynamic accessibility text scale, which the window reports (0.0 means 1.0).
    pub text_scale: Cell<f32>,
    /// Physical safe-area insets reported by the window.
    pub safe_area_insets: Cell<elg_geometry::SafeAreaInsets>,
    /// The titles the app set after the window was made, in order.
    pub titles: RefCell<Vec<String>>,
    /// How often the screen of the window refreshes, thousandths of a hertz, where a test says. A fake
    /// screen is a very fast one, so that frames are not held back for it.
    pub refresh_millihertz: Cell<Option<u32>>,
    /// How many times the app asked how often the screen refreshes.
    pub refresh_asked: Cell<u32>,
    /// Whether the window system gives the window a clock of its own, which a test says.
    pub has_frame_clock: Cell<bool>,
    /// How many ticks of the clock the app asked for, one before each frame it posted.
    pub frames_expected: Cell<u32>,
    /// Whether the window system is changing the window now and has its frames given in step with it, which a
    /// test says.
    pub in_step: Cell<bool>,
    /// Whether, in step, the window system takes the window's images from the thread of the window only, which a
    /// test says.
    pub hands_over: Cell<bool>,
    /// Whether every image of the window (including steady-state frames and background redraws) is handed over to
    /// the thread of the window, as on Wayland.
    pub hands_all_over: Cell<bool>,
    /// The monitor this fake window currently reports being on.
    pub current_monitor: RefCell<Option<MonitorInfo>>,
}

pub struct FakeWindow {
    id: WindowId,
    pub pixel_size: Cell<(u32, u32)>,
    /// Where the window is on the fake desktop: where it was asked to be, and moved by `FakeControl::move_window`.
    position: Rc<Cell<Option<(i32, i32)>>>,
    pub scale: Cell<f32>,
    pub log: Rc<WindowLog>,
    /// What counts how many images the window has been shown, for `images_when_shown`.
    images: RefCell<Option<Box<dyn Fn() -> u64>>>,
}

impl Window for FakeWindow {
    fn id(&self) -> WindowId {
        self.id
    }

    fn pixel_size(&self) -> (u32, u32) {
        self.pixel_size.get()
    }

    fn position(&self) -> Option<(i32, i32)> {
        self.position.get()
    }

    fn scale(&self) -> f32 {
        self.scale.get()
    }

    fn has_frame_clock(&self) -> bool {
        self.log.has_frame_clock.get()
    }

    fn frames_in_step(&self) -> bool {
        self.log.in_step.get()
    }

    fn hands_frames_over(&self) -> bool {
        self.log.hands_over.get() || self.log.hands_all_over.get()
    }

    fn hands_all_frames_over(&self) -> bool {
        self.log.hands_all_over.get()
    }

    fn expect_frame_due(&self) {
        self.log
            .frames_expected
            .set(self.log.frames_expected.get() + 1);
    }

    fn visible(&self) -> bool {
        self.log.shown.get()
    }

    fn dark_mode(&self) -> Option<bool> {
        self.log.dark_mode.get()
    }

    fn reduced_motion(&self) -> bool {
        self.log.reduced_motion.get()
    }

    fn text_scale(&self) -> f32 {
        let scale = self.log.text_scale.get();
        if scale > 0.0 { scale } else { 1.0 }
    }

    fn safe_area_insets(&self) -> elg_geometry::SafeAreaInsets {
        self.log.safe_area_insets.get()
    }

    fn refresh_millihertz(&self) -> Option<u32> {
        self.log.refresh_asked.set(self.log.refresh_asked.get() + 1);

        Some(self.log.refresh_millihertz.get().unwrap_or(1_000_000_000))
    }

    fn current_monitor(&self) -> Option<MonitorInfo> {
        self.log.current_monitor.borrow().clone()
    }

    fn set_title(&self, title: &str) {
        self.log.titles.borrow_mut().push(title.to_owned());
    }

    fn show(&self) {
        self.log.shown.set(true);
        self.log.shown_count.set(self.log.shown_count.get() + 1);

        if let Some(images) = self.images.borrow().as_ref() {
            self.log.images_when_shown.set(Some(images()));
        }
    }

    fn show_unseen(&self) {
        if let Some(images) = self.images.borrow().as_ref() {
            self.log.images_when_put_up_unseen.set(Some(images()));
        }
    }

    fn set_background(&self, color: elg_paint::Color) {
        self.log.backgrounds.borrow_mut().push(color);
    }

    fn hands_first_frame_over(&self) -> bool {
        self.log.hands_first_frame_over.get() && !self.log.shown.get()
    }

    fn hide(&self) {
        self.log.shown.set(false);
    }

    fn can_hide(&self) -> bool {
        !self.log.cannot_hide.get()
    }

    fn request_size(&self, _size: (f32, f32)) {}

    fn request_fullscreen(&self, fullscreen: bool) {
        self.log.fullscreen_requests.borrow_mut().push(fullscreen);
    }

    fn title_bar_double_click(&self) -> elg_platform::controls::DoubleClick {
        self.log.double_click.get()
    }

    fn system_controls_frame(&self) -> elg_geometry::Rect {
        self.log.system_controls.get()
    }

    fn request_drag_move(&self) {
        self.log.drags.borrow_mut().push("move".to_owned());
    }

    fn request_drag_resize(&self, edge: elg_platform::ResizeEdge) {
        self.log.drags.borrow_mut().push(format!("{edge:?}"));
    }

    fn set_cursor(&self, cursor: elg_platform::Cursor) {
        self.log.cursors.borrow_mut().push(cursor);
    }

    fn request_minimize(&self) {
        self.log.chrome_requests.borrow_mut().push("minimize");
    }

    fn request_toggle_maximize(&self) {
        self.log
            .chrome_requests
            .borrow_mut()
            .push("toggle maximize");
    }

    fn focus(&self) {
        self.log.chrome_requests.borrow_mut().push("focus");
    }

    fn request_attention(&self, critical: bool) {
        self.log.chrome_requests.borrow_mut().push(if critical {
            "attention (critical)"
        } else {
            "attention"
        });
    }

    fn start_text_input(&self, secure: bool) {
        self.log
            .text_input
            .borrow_mut()
            .push(format!("start {secure}"));
    }

    fn stop_text_input(&self) {
        self.log.text_input.borrow_mut().push("stop".into());
    }

    fn set_text_input_area(&self, area: (f32, f32, f32, f32), cursor: f32) {
        self.log
            .text_input
            .borrow_mut()
            .push(format!("area {area:?} {cursor}"));
    }

    fn request_close(&self) {}

    fn handles(&self) -> Result<Handles, Error> {
        Err(Error::new(
            elg_core::ErrorKind::Platform,
            "a fake window has no handles",
        ))
    }
}

/// `(x, y, width, height)` in points.
pub type PopupFrame = (f32, f32, f32, f32);

/// Shared between the platform the app owns and the test that scripts it.
#[derive(Default)]
pub struct Control {
    events: Events,
    windows: RefCell<Vec<Rc<FakeWindowShared>>>,
    pub destroyed: RefCell<Vec<WindowId>>,
    /// The windows that were made, with their titles, in order. Popups are not here.
    pub created: RefCell<Vec<(WindowId, String)>>,
    /// What each of those windows was asked for, in the same order.
    pub descs: RefCell<Vec<WindowDesc>>,
    pub waits: Cell<u64>,
    /// What a window made from now on reports of the system's colour scheme.
    pub initial_dark_mode: Cell<Option<bool>>,
    /// What a window made from now on reports of reduced motion.
    pub initial_reduced_motion: Cell<bool>,
    /// What a window made from now on reports of dynamic text scale (0.0 defaults to 1.0).
    pub initial_text_scale: Cell<f32>,
    /// What a window made from now on reports of safe-area insets.
    pub initial_safe_area_insets: Cell<elg_geometry::SafeAreaInsets>,
    /// How often the screen of a window made from now on refreshes, thousandths of a hertz; none for
    /// the fake screen's own, which is very fast.
    pub initial_refresh_millihertz: Cell<Option<u32>>,
    /// Whether a window made from now on has a clock of the window system's own: it is told of its ticks only
    /// when a test sends `Event::FrameDue`.
    pub initial_frame_clock: Cell<bool>,
    /// Whether a window made from now on has its first frame held for the thread of the window to present as it is
    /// shown.
    pub initial_hands_first_frame_over: Cell<bool>,
    /// Whether a window made from now on hands every frame over to the thread of the window (Wayland behaviour).
    pub initial_hands_all_over: Cell<bool>,
    /// Whether the window system has no way to hide a window made from now on (Wayland behaviour).
    pub initial_cannot_hide: Cell<bool>,
    /// The accent colour that the fake system has, and how many times the app asked for it.
    pub accent: Cell<Option<Color>>,
    pub accent_asked: Cell<u32>,
    /// Whether the fake system answers later, from another thread, as one that has to wait does.
    pub accent_later: Cell<bool>,
    /// How many windows can be made before making one fails.
    pub window_limit: Cell<Option<usize>>,
    /// What was put on the clipboard, in order.
    pub clipboard: RefCell<Vec<String>>,
    /// What is on the clipboard now.
    pub clipboard_now: RefCell<Option<String>>,
    /// HTML currently on the fake clipboard.
    pub clipboard_html: RefCell<Option<String>>,
    /// RGBA image currently on the fake clipboard.
    pub clipboard_image: RefCell<Option<ClipboardImage>>,
    /// File paths currently on the fake clipboard.
    pub clipboard_files: RefCell<Option<Vec<std::path::PathBuf>>>,
    /// Makes putting something on the clipboard, and reading it, fail.
    pub clipboard_fails: Cell<bool>,
    /// Connected monitors reported by `FakePlatform::monitors`.
    pub monitors: RefCell<Vec<MonitorInfo>>,
    /// Initial monitor assigned to newly created fake windows.
    pub initial_monitor: RefCell<Option<MonitorInfo>>,
    /// Whether the platform can make popups of windows.
    pub popups_supported: Cell<bool>,
    /// Whether the fake platform behaves as a single-window backend (like Web).
    pub single_window: Cell<bool>,
    /// Whether the fake system shows the app's menus itself, and what it was given for each window, in order.
    pub shows_menus: Cell<bool>,
    pub menus: RefCell<Vec<(WindowId, Vec<elg_platform::MenuEntry>)>>,
    /// Whether the host runs the turns, so that the platform cannot wait for events.
    pub hosted: Cell<bool>,
    /// The popups that were made, with the window that each is a popup of.
    pub popup_windows: RefCell<Vec<(WindowId, elg_platform::PopupSpec)>>,
    /// Where popups were put, in order: `(x, y, width, height)` in the points of the parent.
    pub popup_frames: RefCell<Vec<(WindowId, PopupFrame)>>,
    /// What the fake system asks before it ends the program.
    pub may_quit: RefCell<Option<elg_platform::QuitQuery>>,
    /// The trees that screen readers were given, in order.
    pub access: RefCell<Vec<(WindowId, elg_platform::AccessSnapshot)>>,
}

struct FakeWindowShared {
    id: WindowId,
    pixel_size: Cell<(u32, u32)>,
    position: Rc<Cell<Option<(i32, i32)>>>,
    scale: Cell<f32>,
    log: Rc<WindowLog>,
}

impl Control {
    /// Tells the app something happened.
    pub fn send(&self, event: Event) {
        let (queue, signal) = &*self.events;

        queue.lock().unwrap().push_back(event);
        signal.notify_all();
    }

    /// A way to tell the app something from another thread.
    pub fn sender(&self) -> impl Fn(Event) + Send + 'static {
        let events = self.events.clone();

        move |event| {
            let (queue, signal) = &*events;

            queue.lock().unwrap().push_back(event);
            signal.notify_all();
        }
    }

    /// Makes the system dark or light for a window, and tells the app.
    pub fn set_dark_mode(&self, window: WindowId, dark: bool) {
        self.log(window).dark_mode.set(Some(dark));
        self.send(Event::DarkModeChanged { window, dark });
    }

    /// Changes the system reduced-motion setting for a window, and tells the app.
    pub fn set_reduced_motion(&self, window: WindowId, reduced: bool) {
        self.log(window).reduced_motion.set(reduced);
        self.send(Event::ReducedMotionChanged { window, reduced });
    }

    /// Changes the system dynamic text scale for a window, and tells the app.
    pub fn set_text_scale(&self, window: WindowId, scale: f32) {
        self.log(window).text_scale.set(scale);
        self.send(Event::TextScaleChanged { window, scale });
    }

    /// Changes the physical safe-area insets for a window, and tells the app.
    pub fn set_safe_area_insets(&self, window: WindowId, insets: elg_geometry::SafeAreaInsets) {
        self.log(window).safe_area_insets.set(insets);
        self.send(Event::SafeAreaInsetsChanged { window, insets });
    }

    /// Makes a window another size, and tells the app.
    pub fn resize(&self, window: WindowId, pixel_size: (u32, u32)) {
        if let Some(shared) = self.windows.borrow().iter().find(|w| w.id == window) {
            shared.pixel_size.set(pixel_size);
        }

        self.send(Event::Resized { window, pixel_size });
    }

    /// Moves a window on the fake desktop, as the person would; the window system tells the app nothing of it.
    pub fn move_window(&self, window: WindowId, position: (i32, i32)) {
        if let Some(shared) = self.windows.borrow().iter().find(|w| w.id == window) {
            shared.position.set(Some(position));
        }
    }

    pub fn log(&self, window: WindowId) -> Rc<WindowLog> {
        self.windows
            .borrow()
            .iter()
            .find(|w| w.id == window)
            .map(|w| w.log.clone())
            .expect("the window exists")
    }
}

struct FakeClipboard {
    control: Rc<Control>,
}

impl Clipboard for FakeClipboard {
    fn text(&self) -> Result<Option<String>, Error> {
        if self.control.clipboard_fails.get() {
            return Err(Error::platform("the fake clipboard is closed"));
        }

        Ok(self.control.clipboard_now.borrow().clone())
    }

    fn set_text(&self, text: &str) -> Result<(), Error> {
        if self.control.clipboard_fails.get() {
            return Err(Error::platform("the fake clipboard is closed"));
        }

        self.control.clipboard.borrow_mut().push(text.to_owned());
        *self.control.clipboard_now.borrow_mut() = Some(text.to_owned());
        *self.control.clipboard_html.borrow_mut() = None;
        *self.control.clipboard_image.borrow_mut() = None;
        *self.control.clipboard_files.borrow_mut() = None;

        Ok(())
    }

    fn html(&self) -> Result<Option<String>, Error> {
        if self.control.clipboard_fails.get() {
            return Err(Error::platform("the fake clipboard is closed"));
        }

        Ok(self.control.clipboard_html.borrow().clone())
    }

    fn set_html(&self, html: &str, alt_text: Option<&str>) -> Result<(), Error> {
        if self.control.clipboard_fails.get() {
            return Err(Error::platform("the fake clipboard is closed"));
        }

        *self.control.clipboard_html.borrow_mut() = Some(html.to_owned());
        *self.control.clipboard_now.borrow_mut() = alt_text.map(str::to_owned);
        *self.control.clipboard_image.borrow_mut() = None;
        *self.control.clipboard_files.borrow_mut() = None;

        Ok(())
    }

    fn image(&self) -> Result<Option<ClipboardImage>, Error> {
        if self.control.clipboard_fails.get() {
            return Err(Error::platform("the fake clipboard is closed"));
        }

        Ok(self.control.clipboard_image.borrow().clone())
    }

    fn set_image(&self, image: &ClipboardImage) -> Result<(), Error> {
        if self.control.clipboard_fails.get() {
            return Err(Error::platform("the fake clipboard is closed"));
        }

        *self.control.clipboard_image.borrow_mut() = Some(image.clone());
        *self.control.clipboard_now.borrow_mut() = None;
        *self.control.clipboard_html.borrow_mut() = None;
        *self.control.clipboard_files.borrow_mut() = None;

        Ok(())
    }

    fn files(&self) -> Result<Option<Vec<std::path::PathBuf>>, Error> {
        if self.control.clipboard_fails.get() {
            return Err(Error::platform("the fake clipboard is closed"));
        }

        Ok(self.control.clipboard_files.borrow().clone())
    }

    fn set_files(&self, paths: &[std::path::PathBuf]) -> Result<(), Error> {
        if self.control.clipboard_fails.get() {
            return Err(Error::platform("the fake clipboard is closed"));
        }

        *self.control.clipboard_files.borrow_mut() = Some(paths.to_vec());
        *self.control.clipboard_now.borrow_mut() = None;
        *self.control.clipboard_html.borrow_mut() = None;
        *self.control.clipboard_image.borrow_mut() = None;

        Ok(())
    }

    fn clear(&self) -> Result<(), Error> {
        if self.control.clipboard_fails.get() {
            return Err(Error::platform("the fake clipboard is closed"));
        }

        *self.control.clipboard_now.borrow_mut() = None;
        *self.control.clipboard_html.borrow_mut() = None;
        *self.control.clipboard_image.borrow_mut() = None;
        *self.control.clipboard_files.borrow_mut() = None;

        Ok(())
    }
}

pub struct FakePlatform {
    control: Rc<Control>,
    windows: HashMap<WindowId, FakeWindow>,
    next: u32,
    shown: Shown,
}

impl FakePlatform {
    pub fn new(shown: Shown) -> (Self, Rc<Control>) {
        let control = Rc::new(Control::default());

        (
            Self {
                control: control.clone(),
                windows: HashMap::new(),
                next: 1,
                shown,
            },
            control,
        )
    }
}

impl Platform for FakePlatform {
    fn request_accent_color(&self, done: elg_platform::AccentAnswer) {
        self.control
            .accent_asked
            .set(self.control.accent_asked.get() + 1);

        let color = self.control.accent.get();

        if self.control.accent_later.get() {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                done(color);
            });
        } else {
            done(color);
        }
    }

    fn can_wait(&self) -> bool {
        !self.control.hosted.get()
    }

    fn supports_multiple_windows(&self) -> bool {
        !self.control.single_window.get()
    }

    fn supports_popups(&self) -> bool {
        self.control.popups_supported.get()
    }

    fn ask_before_quitting(&mut self, may_quit: Option<elg_platform::QuitQuery>) {
        *self.control.may_quit.borrow_mut() = may_quit;
    }

    fn shows_menus(&self) -> bool {
        self.control.shows_menus.get()
    }

    fn set_menus(&mut self, window: WindowId, menus: &[elg_platform::MenuEntry]) {
        self.control
            .menus
            .borrow_mut()
            .push((window, menus.to_vec()));
    }

    fn set_popup_frame(&self, popup: WindowId, frame: (f32, f32, f32, f32)) {
        self.control.popup_frames.borrow_mut().push((popup, frame));
    }

    fn usable_area(&self, _window: WindowId) -> Option<(f32, f32, f32, f32)> {
        Some((0.0, 0.0, 800.0, 600.0))
    }

    fn update_accessibility(&mut self, window: WindowId, tree: &elg_platform::AccessSnapshot) {
        self.control
            .access
            .borrow_mut()
            .push((window, tree.clone()));
    }

    fn create_window(&mut self, desc: &WindowDesc) -> Result<WindowId, Error> {
        if self
            .control
            .window_limit
            .get()
            .is_some_and(|limit| self.windows.len() >= limit)
        {
            return Err(Error::new(
                elg_core::ErrorKind::Platform,
                "a fake window could not be made",
            ));
        }

        let id = WindowId(self.next);

        self.next += 1;

        if let Some(popup) = desc.popup {
            self.control.popup_windows.borrow_mut().push((id, popup));
        } else {
            self.control
                .created
                .borrow_mut()
                .push((id, desc.title.clone()));
            self.control.descs.borrow_mut().push(desc.clone());
        }

        let log = Rc::new(WindowLog::default());

        log.made_fullscreen.set(desc.fullscreen);
        log.dark_mode.set(self.control.initial_dark_mode.get());
        log.reduced_motion
            .set(self.control.initial_reduced_motion.get());
        log.text_scale.set(self.control.initial_text_scale.get());
        log.safe_area_insets
            .set(self.control.initial_safe_area_insets.get());
        log.refresh_millihertz
            .set(self.control.initial_refresh_millihertz.get());
        log.has_frame_clock
            .set(self.control.initial_frame_clock.get());
        log.hands_first_frame_over
            .set(self.control.initial_hands_first_frame_over.get());
        log.hands_all_over
            .set(self.control.initial_hands_all_over.get());
        log.cannot_hide.set(self.control.initial_cannot_hide.get());
        *log.current_monitor.borrow_mut() = self.control.initial_monitor.borrow().clone();
        let pixel_size = (desc.size.0 as u32, desc.size.1 as u32);

        let position = Rc::new(Cell::new(desc.position));
        let shared = Rc::new(FakeWindowShared {
            id,
            pixel_size: Cell::new(pixel_size),
            position: position.clone(),
            scale: Cell::new(1.0),
            log: log.clone(),
        });

        self.control.windows.borrow_mut().push(shared.clone());

        let shown = self.shown.clone();
        let images = Box::new(move || {
            shown
                .lock()
                .unwrap()
                .get(&elg_render::WindowId(id.0))
                .map_or(0, |record| record.lock().unwrap().count)
        });

        self.windows.insert(
            id,
            FakeWindow {
                id,
                pixel_size: Cell::new(pixel_size),
                position,
                scale: Cell::new(1.0),
                log,
                images: RefCell::new(Some(images)),
            },
        );

        Ok(id)
    }

    fn destroy_window(&mut self, window: WindowId) {
        self.windows.remove(&window);
        self.control.destroyed.borrow_mut().push(window);
    }

    fn window(&self, window: WindowId) -> Option<&dyn Window> {
        let fake = self.windows.get(&window)?;

        // What the test changed through the control is what the window says.
        if let Some(shared) = self
            .control
            .windows
            .borrow()
            .iter()
            .find(|w| w.id == window)
        {
            fake.pixel_size.set(shared.pixel_size.get());
            fake.scale.set(shared.scale.get());
        }

        Some(fake)
    }

    fn wait_event(&mut self, timeout: Option<Duration>) -> Option<Event> {
        self.control.waits.set(self.control.waits.get() + 1);

        // A host that runs the turns would be stopped by a wait: it is an error, not a delay.
        assert!(
            !self.control.hosted.get(),
            "a platform that cannot wait was waited on"
        );

        let (queue, signal) = &*self.control.events;
        let mut events = queue.lock().unwrap();
        let end = timeout.map(|t| Instant::now() + t);

        loop {
            if let Some(event) = events.pop_front() {
                return Some(event);
            }

            events = match end {
                None => signal.wait(events).unwrap(),
                Some(end) => {
                    let left = end.saturating_duration_since(Instant::now());

                    if left.is_zero() {
                        return None;
                    }

                    signal.wait_timeout(events, left).unwrap().0
                }
            };
        }
    }

    fn poll_event(&mut self) -> Option<Event> {
        self.control.events.0.lock().unwrap().pop_front()
    }

    fn waker(&self) -> Waker {
        let events = self.control.events.clone();

        Arc::new(move || {
            events.0.lock().unwrap().push_back(Event::Wake);
            events.1.notify_all();
        })
    }

    fn clipboard(&mut self) -> Option<Rc<dyn Clipboard>> {
        Some(Rc::new(FakeClipboard {
            control: self.control.clone(),
        }))
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        self.control.monitors.borrow().clone()
    }
}

/// One frame a window's content was asked for: its size in points, the scale and its size in pixels.
pub type SeenFrame = (Size, f32, (u32, u32));

/// What a window's content was asked for.
#[derive(Default)]
pub struct Seen {
    pub frames: RefCell<Vec<SeenFrame>>,
}

/// What content does with what the user did: true when it needs a frame.
pub type OnInput = Box<dyn FnMut(&WindowHandle, &InputEvent) -> bool>;

/// What content does as it builds frame number `n` (from 1): true when it animates.
pub type OnBuild = Box<dyn FnMut(usize, &FrameRequest) -> bool>;

/// Content that draws a bar and records every frame it is asked for.
pub struct Counting {
    pub seen: Rc<Seen>,
    /// Called with the frame's number, from 1, as it is built.
    pub on_build: OnBuild,
    /// Called with what the user did, and says whether a frame is needed.
    pub on_input: Option<OnInput>,
}

impl Counting {
    pub fn new(
        seen: Rc<Seen>,
        on_build: impl FnMut(usize, &FrameRequest) -> bool + 'static,
    ) -> Self {
        Self {
            seen,
            on_build: Box::new(on_build),
            on_input: None,
        }
    }

    pub fn with_input(
        mut self,
        on_input: impl FnMut(&WindowHandle, &InputEvent) -> bool + 'static,
    ) -> Self {
        self.on_input = Some(Box::new(on_input));

        self
    }
}

impl WindowContent for Counting {
    fn input(&mut self, window: &WindowHandle, event: &InputEvent) -> bool {
        match &mut self.on_input {
            Some(on_input) => on_input(window, event),
            None => false,
        }
    }

    fn build(&mut self, request: &FrameRequest) -> Built {
        let number = {
            let mut frames = self.seen.frames.borrow_mut();

            frames.push((request.size, request.scale, request.pixel_size));

            frames.len()
        };

        let animating = (self.on_build)(number, request);

        let bar = Command::Rect(RectCommand {
            // A little further each frame, so that every frame has something to draw.
            rect: Rect::new(2.0 + (number % 20) as f32, 2.0, 10.0, 10.0),
            radii: CornerRadii::default(),
            fill: ShapeStyle::Color(Color::new(0.9, 0.2, 0.2, 1.0)),
            border: Color::CLEAR,
            border_width: 0.0,
        });

        Built {
            scene: Scene {
                size: request.size,
                scale: request.scale,
                // The window's colour where it was asked for one, as a view's content draws it.
                background: request.background.unwrap_or(Color::BLACK),
                commands: vec![bar],
            },
            animating,
        }
    }
}

/// An app run on a fake platform and an offscreen backend.
pub struct Harness {
    pub app: App,
    pub control: Rc<Control>,
    pub shown: Shown,
    platform: Option<FakePlatform>,
    backend: Option<OffscreenBackend>,
}

impl Harness {
    pub fn new() -> Self {
        Self::with_options(GpuOptions::from_env())
    }

    pub fn with_options(options: GpuOptions) -> Self {
        let (backend, shown) = OffscreenBackend::new(options);
        let (platform, control) = FakePlatform::new(shown.clone());
        let app = App::new();

        // The tests that check what a window has in it as it is shown wait for its first frame, which a software
        // adapter or Metal makes slowly: they are not about how long a window may be blank.
        app.set_first_frame_timeout(Duration::from_secs(30));

        // The same adapter may still be making its pipelines for a frame that was drawn a moment before the window
        // closed: the end of a run waits for the render thread as long, so that the windows are destroyed.
        app.set_stop_timeout(Duration::from_secs(60));

        Self {
            app,
            control,
            shown,
            platform: Some(platform),
            backend: Some(backend),
        }
    }

    /// Makes the offscreen backend draw on the thread that runs the app, as the web does.
    pub fn inline_renderer(&mut self) {
        self.backend = self.backend.take().map(OffscreenBackend::inline);
    }

    pub fn run(&mut self) -> Result<ExitCode, Error> {
        let platform = self.platform.take().expect("run once");
        let backend = self.backend.take().expect("run once");

        self.app.run_with(Box::new(platform), Box::new(backend))
    }

    /// Runs the app as the loop of a window system does, with `drive` as that loop: it is given the host, and calls it.
    pub fn run_on_loop(
        &mut self,
        drive: impl FnOnce(&mut dyn elg_platform::Host) -> Result<ExitCode, Error> + 'static,
    ) -> Result<ExitCode, Error> {
        let platform = self.platform.take().expect("run once");
        let backend = self.backend.take().expect("run once");

        self.app.run_on_loop(
            elg_platform::SystemLoop::new(drive),
            Box::new(platform),
            Box::new(backend),
        )
    }

    /// Runs on this graphics backend instead of the offscreen one.
    pub fn run_on(&mut self, backend: Box<dyn elg_app::Backend>) -> Result<ExitCode, Error> {
        let platform = self.platform.take().expect("run once");

        self.app.run_with(Box::new(platform), backend)
    }

    /// How many images were shown in the window.
    pub fn images(&self, window: u32) -> u64 {
        images_in(&self.shown, window)
    }
}

/// How many images were shown in the window, for content that is built while the app runs and cannot borrow the
/// harness.
pub fn images_in(shown: &Shown, window: u32) -> u64 {
    shown
        .lock()
        .unwrap()
        .get(&elg_render::WindowId(window))
        .map_or(0, |record| record.lock().unwrap().count)
}

/// How many of the images of the window the render thread was asked to hold for the thread of the window.
pub fn held_in(shown: &Shown, window: u32) -> u64 {
    shown
        .lock()
        .unwrap()
        .get(&elg_render::WindowId(window))
        .map_or(0, |record| record.lock().unwrap().held)
}

/// The fonts the checked-in test files make, as the system font.
pub fn test_fonts() -> elg_ui::Fonts {
    use elg_text::{FontDescription, FontLibrary, Weight};

    let mut library = FontLibrary::new();

    for (data, weight) in [
        (
            &include_bytes!("../../../elg-text/tests/data/NotoSans-Regular-golden.ttf")[..],
            400,
        ),
        (
            &include_bytes!("../../../elg-text/tests/data/NotoSans-Bold-golden.ttf")[..],
            700,
        ),
    ] {
        let description = FontDescription {
            family: "Noto Sans".to_owned(),
            weight: Weight(weight),
            italic: false,
        };

        library.register(data, 0, description).expect("a font");
    }

    elg_ui::Fonts::new(std::sync::Arc::new(library), "Noto Sans")
}

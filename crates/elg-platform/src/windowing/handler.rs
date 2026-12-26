//! Shared state between winit's `ApplicationHandler` callbacks and [`super::WinitPlatform`].

use super::chrome::{self, controls as system_controls};
use super::key_map::{self as input, Translator, key_of};
use super::popups::{self as popup_window, wayland as wayland_popups};
use super::presentation::{composition, display_clock, live_resize, metal_layer};
use super::window::{SizeRequests, WinitWindow};
use super::{Wake, access};
use crate::translate::key_events;
use crate::{DropEvent, Event, InputEvent, TitleBar, Window, WindowDesc, WindowId};
use elg_core::Error;
use raw_window_handle::HasWindowHandle;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::Fullscreen;

/// The longest that a change of a window is held for the next refresh of the display (`Shared::wait_for_refresh`): a
/// refresh of 30 Hz, for a tick that does not come.
const REFRESH_WAIT: Duration = Duration::from_millis(33);

/// What winit's handler and the platform both reach. Each part is behind a cell of its own, borrowed for an
/// instant and never across a call into anything else, so that the platform can be used from inside a callback
/// (a turn of the app that a callback runs) without a borrow of the whole state in the way.
#[derive(Default)]
pub(super) struct Shared {
    /// The windows by the program's id, as the handler reaches them: the platform keeps clones of these.
    pub(super) windows: RefCell<HashMap<WindowId, Rc<WinitWindow>>>,
    pub(super) by_winit: RefCell<HashMap<winit::window::WindowId, WindowId>>,
    /// Windows asked for and not made yet.
    pub(super) requests: RefCell<Vec<(WindowId, WindowDesc)>>,
    /// What came of each request: the window, or why there is none.
    pub(super) made: RefCell<HashMap<WindowId, Result<Rc<WinitWindow>, Error>>>,
    pub(super) events: RefCell<VecDeque<Event>>,
    /// Windows that were asked to close from the program.
    pub(super) closes: Rc<RefCell<Vec<WindowId>>>,
    /// Sizes that a program that pumps the loop asked of its windows, to be asked of the window system inside the next
    /// callback. A change made between two pumps raises its events with no handler installed, and macOS drops them
    /// (winit has none to give them to); made inside a callback they are queued and told.
    pub(super) size_requests: SizeRequests,
    /// Whether the program pumps the loop (`WinitPlatform::new`) and is not run by it.
    pub(super) pumped: Cell<bool>,
    pub(super) translator: RefCell<Translator>,
    /// How the screen readers reach the loop.
    pub(super) proxy: Option<EventLoopProxy<Wake>>,
    /// The clock of the display, for the windows that the window system gives no clock of its own; none where the
    /// system has no source of ticks.
    pub(super) display_clock: Option<Rc<display_clock::DisplayClock>>,
    /// The window that has the keyboard, which an item of the app's menus is chosen in, and the last that was given
    /// menus, where none has it.
    pub(super) focused: Cell<Option<WindowId>>,
    pub(super) menus_of: Cell<Option<WindowId>>,
    /// The loop of the callback that is running, for as long as it runs (see `hosted::ActiveScope`): a
    /// program that is run by the loop makes its windows with it.
    pub(super) active: Cell<Option<NonNull<ActiveEventLoop>>>,
    /// Last monitor snapshot seen from an `ActiveEventLoop`, used as a fallback if `monitors()` is
    /// called outside an active callback before any window exists.
    pub(super) monitors: RefCell<Vec<crate::MonitorInfo>>,
}

/// The clock of the display, whose ticks wake the loop through `proxy`; none where the system has no source of them,
/// and none on Wayland, whose compositor tells each window when to draw (its frame callbacks).
pub(super) fn display_clock(
    proxy: &EventLoopProxy<Wake>,
    wayland: bool,
) -> Option<Rc<display_clock::DisplayClock>> {
    if wayland {
        return None;
    }

    let proxy = std::sync::Mutex::new(proxy.clone());

    display_clock::DisplayClock::new(move || {
        if let Ok(proxy) = proxy.lock() {
            let _ = proxy.send_event(Wake::Tick);
        }
    })
    .map(Rc::new)
}

/// What winit calls into: the shared parts, and nothing of its own.
pub(super) struct Handler(pub(super) Rc<Shared>);

impl Shared {
    /// What the user did with the window, as the event of winit says.
    fn input_events(&self, window: WindowId, event: &WindowEvent) -> Vec<InputEvent> {
        let known = self.windows.borrow().get(&window).cloned();
        let scale = known.as_ref().map_or(1.0, |w| w.window.scale_factor());
        let text_input = known.as_ref().is_some_and(|w| w.text_input.get());

        match event {
            WindowEvent::KeyboardInput {
                event: key,
                is_synthetic,
                ..
            } => {
                let pressed = key.state == ElementState::Pressed;

                if !input::key_is_told(pressed, *is_synthetic) {
                    return Vec::new();
                }

                let location = key.location;
                let by_meaning = key.key_without_modifiers();

                key_events(
                    pressed,
                    key_of(&by_meaning, location),
                    key.repeat,
                    key.text.as_deref(),
                    text_input,
                    self.translator.borrow().modifiers(),
                )
            }
            _ => self.translator.borrow_mut().translate(
                window,
                scale,
                event,
                elg_core::seconds_now(),
            ),
        }
    }

    /// The program's id of the window that winit names, if its frames are shown in step with what the window system
    /// changes of it now.
    pub(super) fn in_step(&self, winit_id: winit::window::WindowId) -> Option<WindowId> {
        let id = self.by_winit.borrow().get(&winit_id).copied()?;
        let window = self.windows.borrow().get(&id).cloned()?;

        window.frames_in_step().then_some(id)
    }

    /// Tells the window manager, of each window whose new size it waits to be told of, that it is drawn: after the frame
    /// of the size was shown in step, and at the end of each turn, so that it never waits on a request that no frame
    /// answers.
    pub(super) fn answer_sync_requests(&self) {
        for window in self.windows.borrow().values() {
            live_resize::answer_sync_request(&window.window);
        }
    }

    /// After a frame was shown in step with a change of a window, holds the window system until a refresh of the
    /// display came since the last change went on (`DisplayClock::pace_change`): it then gives no more than one change
    /// for each refresh, and the frames of the others, which no refresh would show, are not drawn. Where the display
    /// has no clock here (Wayland, X11), nothing waits.
    pub(super) fn wait_for_refresh(&self) {
        if let Some(clock) = &self.display_clock {
            clock.pace_change(REFRESH_WAIT);
        }
    }

    /// Whether the window system runs a loop of its own for one of the windows now (a move or a resize by hand), in which
    /// the program's loop does not turn: its turns are then run as what is delivered comes.
    pub(super) fn in_modal_loop(&self) -> bool {
        self.windows
            .borrow()
            .values()
            .any(|window| live_resize::in_modal_loop(&window.window))
    }

    /// The display refreshed: each window that waited for the tick is told that its next frame is due.
    fn tick(&self) {
        let Some(clock) = &self.display_clock else {
            return;
        };

        let due: Vec<WindowId> = self
            .windows
            .borrow()
            .iter()
            .filter(|(_, window)| window.ticks.is_some() && window.expecting_frame.replace(false))
            .map(|(id, _)| *id)
            .collect();

        clock.ticked(!due.is_empty());
        self.events
            .borrow_mut()
            .extend(due.into_iter().map(Event::FrameDue));
    }

    /// The system's colour scheme changed where winit does not say so: every window is told, as winit tells each of
    /// a change of its theme.
    fn dark_mode_changed(&self, dark: bool) {
        let windows: Vec<WindowId> = self.windows.borrow().keys().copied().collect();

        self.events.borrow_mut().extend(
            windows
                .into_iter()
                .map(|window| Event::DarkModeChanged { window, dark }),
        );
    }

    /// The system's reduced-motion preference changed: every window is told.
    fn reduced_motion_changed(&self, reduced: bool) {
        let windows: Vec<WindowId> = self.windows.borrow().keys().copied().collect();

        self.events.borrow_mut().extend(
            windows
                .into_iter()
                .map(|window| Event::ReducedMotionChanged { window, reduced }),
        );
    }

    /// The system's dynamic text scale changed: every window is told.
    fn text_scale_changed(&self, scale: f32) {
        let windows: Vec<WindowId> = self.windows.borrow().keys().copied().collect();

        self.events.borrow_mut().extend(
            windows
                .into_iter()
                .map(|window| Event::TextScaleChanged { window, scale }),
        );
    }

    /// Re-checks `window`'s physical safe-area insets and pushes `SafeAreaInsetsChanged` when they
    /// differ from what was last reported.
    fn check_safe_area(&self, window: WindowId, known: &WinitWindow) {
        let insets = if known.popup_parent.is_some() {
            elg_geometry::SafeAreaInsets::ZERO
        } else {
            super::chrome::safe_area::insets_of(&known.window)
        };

        if known.safe_area_told.replace(insets) != insets {
            self.events
                .borrow_mut()
                .push_back(Event::SafeAreaInsetsChanged { window, insets });
        }
    }

    /// An item of the menus was chosen: told to the window it was chosen in, where the system says, and otherwise to
    /// the one that has the keyboard. With no window, there is nothing to tell it to.
    fn menu_chosen(&self, window: Option<WindowId>, id: u32) {
        let window = window
            .or(self.focused.get())
            .or(self.menus_of.get())
            .filter(|window| self.windows.borrow().contains_key(window));

        if let Some(window) = window {
            self.events
                .borrow_mut()
                .push_back(Event::MenuChosen { window, id });
        }
    }

    /// What a screen reader did, as events of the program.
    fn access_event(&self, event: access::AccessEvent) {
        let Some(window) = self.by_winit.borrow().get(&event.window).copied() else {
            return;
        };

        match event.request {
            access::AccessRequest::InitialTree => {
                self.events
                    .borrow_mut()
                    .push_back(Event::AccessibilityRequested(window));
            }
            access::AccessRequest::Deactivated => {
                self.events
                    .borrow_mut()
                    .push_back(Event::AccessibilityEnded(window));
            }
            access::AccessRequest::Action(request) => {
                if let Some((target, action)) = access::action_of(&request) {
                    self.events.borrow_mut().push_back(Event::AccessRequested {
                        window,
                        target,
                        action,
                    });
                }
            }
        }
    }

    /// Makes the window `id` asks for, hidden, and puts it among the windows the handler knows. It needs the
    /// active loop of winit, which a callback has and the program otherwise has not.
    pub(super) fn make_window(
        &self,
        event_loop: &ActiveEventLoop,
        id: WindowId,
        desc: &WindowDesc,
    ) -> Result<Rc<WinitWindow>, Error> {
        let mut attributes = winit::window::Window::default_attributes()
            .with_title(desc.title.clone())
            .with_inner_size(LogicalSize::new(
                f64::from(desc.size.0),
                f64::from(desc.size.1),
            ))
            .with_resizable(desc.resizable)
            .with_visible(false)
            .with_fullscreen(desc.fullscreen.then_some(Fullscreen::Borderless(None)));

        if let Some((width, height)) = desc.min_size
            && width.is_finite()
            && height.is_finite()
        {
            attributes = attributes.with_min_inner_size(LogicalSize::new(
                f64::from(width.max(0.0)),
                f64::from(height.max(0.0)),
            ));
        }

        // What `outer_position` said of a window, given back as it was.
        if let Some((x, y)) = desc.position {
            attributes = attributes.with_position(winit::dpi::PhysicalPosition::new(x, y));
        }

        // A popup has no frame and shows through, as it is its own kind of window (`popup_window`).
        let parent = match desc.popup {
            Some(popup) => Some(
                self.windows
                    .borrow()
                    .get(&popup.parent)
                    .cloned()
                    .ok_or_else(|| {
                        Error::gpu("the parent of a popup is not a window".to_string())
                    })?,
            ),
            None => None,
        };

        if let (Some(popup), Some(parent)) = (desc.popup, &parent) {
            attributes = popup_window::attributes(attributes, popup, &parent.window, event_loop);

            if wayland_popups::is_wayland_active(event_loop) {
                attributes = wayland_popups::attributes(attributes, parent.window.id(), desc.size);
            }
        } else {
            attributes = chrome::apply(attributes, desc);
        }

        match event_loop.create_window(attributes) {
            Ok(window) => {
                // A tooltip is only looked at: the pointer goes through it to the window below,
                // so that it does not leave the view that the tooltip is for.
                if desc.popup.is_some_and(|popup| popup.tooltip) {
                    let _ = window.set_cursor_hittest(false);
                }

                let popup = parent
                    .as_ref()
                    .map(|parent| popup_window::PopupWindow::made(&window, &parent.window));

                // Before the window is shown; it is not, and nothing is asked of a screen reader
                // until it asks.
                let access = self
                    .proxy
                    .clone()
                    .filter(|_| desc.popup.is_none())
                    .and_then(|proxy| access::AccessAdapter::new(&window, proxy));

                // For windows whose content covers the title bar, AppKit's server-side drag region
                // starts empty so only the drag areas the app reports move the window.
                let drag_areas = (desc.title_bar != TitleBar::System && desc.popup.is_none())
                    .then(|| chrome::moving::DragAreas::new(&window))
                    .flatten()
                    .map(RefCell::new);

                // The content of this window covers its title bar, and the system's controls are
                // over it: they are put where they were asked to go.
                let controls = (desc.title_bar == TitleBar::Integrated && desc.popup.is_none())
                    .then(|| {
                        system_controls::SystemControls::new(&window, desc.system_controls_position)
                    })
                    .flatten();

                let metal = window
                    .window_handle()
                    .ok()
                    .and_then(|handle| metal_layer::layer_of(handle.as_raw()));
                // Windows: a visual that the images are shown in, and a way for frames in step around it.
                let composition = composition::Composition::new(
                    &window,
                    desc.transparent || desc.popup.is_some(),
                );
                let surface = metal
                    .as_ref()
                    .map(|metal| metal.source.clone())
                    .or_else(|| composition.as_ref().map(|composition| composition.source()));

                // While the person resizes the window, its images are shown in the window system's transaction, which
                // the thread of the window commits with the new size.
                let live_resize = metal.and_then(|metal| {
                    live_resize::LiveResize::new(&window, move |resizing| {
                        metal.present_with_window(resizing)
                    })
                });

                // A compositor's frame callbacks are the clock of a window of Wayland; elsewhere the display's is.
                let wayland = wayland_popups::is_wayland_active(event_loop);
                let ticks = if wayland {
                    None
                } else {
                    self.display_clock.clone()
                };

                let initial_safe_area = if desc.popup.is_some() {
                    elg_geometry::SafeAreaInsets::ZERO
                } else {
                    super::chrome::safe_area::insets_of(&window)
                };

                let made = Rc::new(WinitWindow {
                    id,
                    window,
                    modal_resized: Cell::new(false),
                    wayland,
                    shown: Cell::new(false),
                    cloaked: Cell::new(false),
                    closes: self.closes.clone(),
                    occluded: Cell::new(false),
                    fullscreen_told: Cell::new(false),
                    maximized_told: Cell::new(false),
                    minimized_told: Cell::new(false),
                    safe_area_told: Cell::new(initial_safe_area),
                    text_input: Cell::new(false),
                    access: access.map(RefCell::new),
                    popup_parent: desc.popup.map(|popup| popup.parent),
                    popup,
                    frame_clock: wayland || ticks.is_some(),
                    ticks,
                    expecting_frame: Cell::new(false),
                    deferred_sizes: self.pumped.get().then(|| self.size_requests.clone()),
                    controls,
                    drag_areas,
                    surface,
                    live_resize,
                    composition,
                });

                self.by_winit.borrow_mut().insert(made.window.id(), id);
                self.windows.borrow_mut().insert(id, made.clone());

                Ok(made)
            }
            Err(error) => Err(Error::gpu(format!("could not make a window: {error}"))),
        }
    }

    /// Makes the windows that were asked for. It needs the active loop, which only callbacks have.
    fn serve(&self, event_loop: &ActiveEventLoop) {
        if self.monitors.borrow().is_empty() {
            let primary = event_loop.primary_monitor();
            let snapshot: Vec<_> = event_loop
                .available_monitors()
                .map(|m| super::monitors::from_winit(&m, primary.as_ref()))
                .collect();

            *self.monitors.borrow_mut() = snapshot;
        }

        // Taken first: a borrow in the head of a `for` lasts for the whole loop, across making each window.
        let asked = std::mem::take(&mut *self.requests.borrow_mut());

        for (id, desc) in asked {
            let result = self.make_window(event_loop, id, &desc);

            self.made.borrow_mut().insert(id, result);
        }

        self.ask_for_sizes();
        self.tell_fullscreen_changes();
        self.tell_maximized_changes();
        self.tell_minimized_changes();
        self.tell_drops_complete();
        self.place_system_controls();

        // Clear modal-resize stepping state as soon as a Windows size/move loop exits, even if no
        // further frames are posted for that window.
        for window in self.windows.borrow().values() {
            if !live_resize::in_modal_loop(&window.window) {
                window.modal_resized.set(false);
                if let Some(composition) = &window.composition {
                    composition.set_stepping(false);
                }
            }
        }
    }

    /// Asks the window system for the sizes that the program asked of its windows since the loop was last pumped.
    fn ask_for_sizes(&self) {
        let asked = std::mem::take(&mut *self.size_requests.borrow_mut());

        for (id, size) in asked {
            let known = self.windows.borrow().get(&id).cloned();

            if let Some(known) = known {
                let size = LogicalSize::new(f64::from(size.0), f64::from(size.1));

                // The system may do otherwise, and says what it did with a resize event.
                let _ = known.window.request_inner_size(size);
            }
        }
    }

    /// The window system lays its title bar out again when it chooses, and puts its controls where it
    /// likes: they are put back where they were asked to be, at every turn. A control that is
    /// where it should be is not touched.
    fn place_system_controls(&self) {
        for window in self.windows.borrow().values() {
            if let Some(controls) = &window.controls {
                controls.place();
            }
        }
    }

    /// The end of a drop of files: winit tells each file, and not that there are no more, so it
    /// is told once the events that came together have all been seen.
    fn tell_drops_complete(&self) {
        for window in self.translator.borrow_mut().finish_drops() {
            self.events.borrow_mut().push_back(Event::Input {
                window,
                event: InputEvent::Drop(DropEvent::Complete),
            });
        }
    }

    /// A window system that does not say a window was minimized by telling that it cannot be seen
    /// is asked, as it is for fullscreen, and what changed is told as a change of visibility.
    fn tell_minimized_changes(&self) {
        let mut changes: Vec<(WindowId, bool)> = Vec::new();

        for (id, window) in self.windows.borrow().iter() {
            let now = window.window.is_minimized().unwrap_or(false);

            if window.minimized_told.replace(now) != now {
                changes.push((*id, !now && !window.occluded.get()));
            }
        }

        changes.sort_by_key(|(id, _)| *id);

        self.events.borrow_mut().extend(
            changes
                .into_iter()
                .map(|(window, visible)| Event::VisibilityChanged { window, visible }),
        );
    }

    /// winit has no event for a window being maximized either, and so it is asked as fullscreen is.
    fn tell_maximized_changes(&self) {
        let mut changes: Vec<(WindowId, bool)> = Vec::new();

        for (id, window) in self.windows.borrow().iter() {
            let now = window.maximized();

            if window.maximized_told.replace(now) != now {
                changes.push((*id, now));
            }
        }

        changes.sort_by_key(|(id, _)| *id);

        self.events.borrow_mut().extend(
            changes
                .into_iter()
                .map(|(window, maximized)| Event::MaximizedChanged { window, maximized }),
        );
    }

    /// winit has no event for a window becoming fullscreen or leaving it, so each window is asked
    /// whenever the loop turns, and what differs from what was last told is told. Where the window
    /// system confirms the change (Wayland) this is what it did; where winit answers with what was
    /// asked for until the window system acts (X11), it is that.
    fn tell_fullscreen_changes(&self) {
        let mut changes: Vec<(WindowId, bool)> = Vec::new();

        for (id, window) in self.windows.borrow().iter() {
            let now = window.window.fullscreen().is_some();

            if window.fullscreen_told.replace(now) != now {
                changes.push((*id, now));
            }
        }

        // In the order the windows were made, so that what is told does not depend on the map.
        changes.sort_by_key(|(id, _)| *id);

        self.events.borrow_mut().extend(
            changes
                .into_iter()
                .map(|(window, fullscreen)| Event::FullscreenChanged { window, fullscreen }),
        );
    }
}

impl ApplicationHandler<Wake> for Handler {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.0.serve(event_loop);
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, _cause: winit::event::StartCause) {
        self.0.serve(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Wake) {
        match event {
            Wake::Plain => self.0.events.borrow_mut().push_back(Event::Wake),
            Wake::Tick => self.0.tick(),
            Wake::Access(event) => self.0.access_event(event),
            Wake::Menu { window, id } => self.0.menu_chosen(window, id),
            Wake::DarkMode(dark) => self.0.dark_mode_changed(dark),
            Wake::ReducedMotion(reduced) => self.0.reduced_motion_changed(reduced),
            Wake::TextScale(scale) => self.0.text_scale_changed(scale),
            Wake::OpenUrls(urls) => {
                if !urls.is_empty() {
                    self.0.events.borrow_mut().push_back(Event::OpenUrls(urls));
                }
            }
            Wake::OpenFiles(paths) => {
                if !paths.is_empty() {
                    self.0
                        .events
                        .borrow_mut()
                        .push_back(Event::OpenFiles(paths));
                }
            }
        }

        self.0.serve(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.0.serve(event_loop);
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        winit_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        let shared = &self.0;
        let Some(window) = shared.by_winit.borrow().get(&winit_id).copied() else {
            return;
        };

        // The adapter of the window sees every event of it, before the program does.
        let known = shared.windows.borrow().get(&window).cloned();

        if let Some(known) = &known
            && let Some(access) = &known.access
        {
            access.borrow_mut().process_event(&known.window, &event);
        }

        let inputs = shared.input_events(window, &event);

        shared.events.borrow_mut().extend(
            inputs
                .into_iter()
                .map(|event| Event::Input { window, event }),
        );

        let mapped = match event {
            WindowEvent::Resized(size) => {
                // Only enter synchronous copy-model live resize when the modal loop actually
                // changes the window's size, not when dragging the title bar to move it.
                if let Some(known) = &known {
                    if live_resize::in_modal_loop(&known.window) {
                        known.modal_resized.set(true);
                    }
                    shared.check_safe_area(window, known);
                }

                Some(Event::Resized {
                    window,
                    pixel_size: (size.width, size.height),
                })
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(known) = &known {
                    shared.check_safe_area(window, known);
                }

                Some(Event::ScaleChanged {
                    window,
                    scale: scale_factor as f32,
                })
            }
            WindowEvent::Moved(_) => Some(Event::Moved(window)),
            WindowEvent::CloseRequested => Some(Event::CloseRequested(window)),
            WindowEvent::Focused(focused) => {
                if focused {
                    shared.focused.set(Some(window));
                    super::chrome::a11y_prefs::refresh();
                } else if shared.focused.get() == Some(window) {
                    shared.focused.set(None);
                }

                Some(Event::FocusChanged { window, focused })
            }
            WindowEvent::Occluded(occluded) => {
                if let Some(known) = &known {
                    known.occluded.set(occluded);
                }

                Some(Event::VisibilityChanged {
                    window,
                    visible: !occluded,
                })
            }
            // The redraw that follows a frame that was asked for is the compositor's tick; any other is the window
            // being exposed. A window that the display's clock ticks for is told of the tick on its own.
            WindowEvent::RedrawRequested => {
                let ticked = known.as_ref().is_some_and(|known| {
                    known.ticks.is_none() && known.expecting_frame.replace(false)
                });

                Some(if ticked {
                    Event::FrameDue(window)
                } else {
                    Event::Exposed(window)
                })
            }
            WindowEvent::ThemeChanged(theme) => Some(Event::DarkModeChanged {
                window,
                dark: theme == winit::window::Theme::Dark,
            }),
            _ => None,
        };

        shared.events.borrow_mut().extend(mapped);
    }
}

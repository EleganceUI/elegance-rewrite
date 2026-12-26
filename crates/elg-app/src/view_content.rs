//! A window that shows a view.

use crate::window::{Built, FrameRequest, WindowContent, WindowHandle};
use crate::{AppEvents, AppHandle, AppKey};
use elg_animation::ReducedMotionScope;
use elg_core::seconds_now;
use elg_geometry::{SafeAreaInsets, Size};
use elg_platform::{Cursor, InputEvent, TitleBar};
use elg_reactive::{State, flush_effects, without_scope};
use elg_ui::{
    ClipboardBackend, ClipboardHandle, ClipboardKey, ColorSchemeKey, DisabledKey,
    DynamicTypeScaleKey, ElementId, EnvironmentExt, EnvironmentValues, EventDispatcher,
    FewerEffectsKey, FloatingLayer, FocusKey, FocusManager, Fonts, FontsKey, IntoView, KeyEvent,
    KeyKind, KeyTaken, KeyboardShortcut, MenuBar, MenuBarKey, MenuRequest, Mount, OpenedFromKey,
    PointerStyle, PopupHostKey, ReducedMotionKey, SafeAreaInsetsKey, TextInputState, ThemeColor,
    TreeRef, View, WindowHost, WindowKey, WindowRef, build_frame, window_layer,
};
use std::rc::Rc;

/// Shows a view in a window: it is mounted when the first frame is built, and a frame is made of
/// it each time the window needs one, and when anything it shows changes. What the user does with
/// the window goes to the views in it.
pub struct ViewContent {
    view: View,
    environment: EnvironmentValues,
    tree: TreeRef,
    mount: Option<Mount>,
    /// There from the time the view is mounted.
    events: Option<EventDispatcher>,
    /// Whether the platform's text input is on for the view that has focus.
    text_input: Option<TextInputState>,
    /// When a frame is needed next though nothing else changes, from the last one.
    wake_at: Option<f64>,
    /// The fonts of the window, once it is mounted, and how many faces had their data then: when
    /// more have, the text of the window is measured and drawn again.
    fonts: Option<(Fonts, u64)>,
    /// What views read the clipboard of the window through, once the window is known.
    clipboard: ClipboardHandle,
    /// Whether the window is drawn with fewer effects, which views read.
    fewer_effects: State<bool>,
    /// The colour scheme of the window: the system's where it says, which views read as
    /// `ColorSchemeKey` unless they are given another.
    color_scheme: State<elg_ui::ColorScheme>,
    /// Whether reduced motion is active for this window (`ReducedMotionKey`).
    reduced_motion: State<bool>,
    /// The system's dynamic accessibility text scale (`DynamicTypeScaleKey`).
    text_scale: State<f32>,
    /// The window's physical safe-area insets in logical points (`SafeAreaInsetsKey`).
    safe_area_insets: State<SafeAreaInsets>,
    /// The menu bar of the app, and what ends its run.
    menu_bar: Option<(MenuBar, AppHandle)>,
    /// The menu bar is drawn at the top of the window: the system shows none.
    menu_bar_drawn: bool,
    /// What the app does with the events of its windows, which is around the view.
    app_events: AppEvents,
    /// The element of the layer above the view, once it is mounted: what the app does with events is around that.
    layer: Option<ElementId>,
    /// The tree a screen reader was last given: what the actions it asks for are done by.
    access: Option<elg_ui::AccessTree>,
    /// Whether nothing is drawn behind the view: the window is see-through where the view is not.
    transparent: bool,
    /// Whether the arrows, Home and End move among what takes focus, as in a menu.
    menu_navigation: bool,
    /// Where focus was when a sheet opened in front of this content.
    covered_focus: Option<elg_ui::SavedFocus>,
    /// How the view is made again: for content that was made from a function of the app, which is
    /// patched while the app runs.
    root: Option<Rc<dyn Fn() -> View>>,
    /// The status of patching that the view shows, and which patches and statuses this has seen.
    #[cfg(feature = "hotreload")]
    patching: Option<Patching>,
}

/// What content that is patched while it runs keeps of it.
#[cfg(feature = "hotreload")]
struct Patching {
    status: State<crate::hotreload::PatchStatus>,
    patches_seen: u64,
    status_seen: u64,
    /// Takes "Reloaded" from the badge after a moment.
    clear: Option<elg_reactive::Timer>,
    /// Set when `remount` replaces `self.tree`, cleared once the run reattaches the inspector.
    remounted: bool,
}

/// The window, for the views that act on it.
impl WindowHost for WindowHandle {
    fn close(&self) {
        WindowHandle::close(self);
    }

    fn minimize(&self) {
        WindowHandle::minimize(self);
    }

    fn toggle_maximized(&self) {
        WindowHandle::toggle_maximized(self);
    }

    fn focus(&self) {
        WindowHandle::focus(self);
    }

    fn is_maximized(&self) -> bool {
        WindowHandle::is_maximized(self)
    }

    fn is_active(&self) -> bool {
        WindowHandle::is_active(self)
    }

    fn title_bar(&self) -> TitleBar {
        WindowHandle::title_bar(self)
    }
}

/// The shape of the mouse pointer for a style that views gave.
fn cursor_of(style: PointerStyle) -> Cursor {
    match style {
        PointerStyle::Automatic | PointerStyle::Arrow => Cursor::Default,
        PointerStyle::Pointer => Cursor::Pointer,
        PointerStyle::Text => Cursor::Text,
        PointerStyle::Crosshair => Cursor::Crosshair,
        PointerStyle::Move => Cursor::Move,
        PointerStyle::Wait => Cursor::Wait,
        PointerStyle::Progress => Cursor::Progress,
        PointerStyle::ResizeHorizontal => Cursor::ResizeHorizontal,
        PointerStyle::ResizeVertical => Cursor::ResizeVertical,
        PointerStyle::ResizeNwse => Cursor::ResizeNwse,
        PointerStyle::ResizeNesw => Cursor::ResizeNesw,
        PointerStyle::NotAllowed => Cursor::NotAllowed,
    }
}

/// The clipboard of a window, for the views in it.
struct WindowClipboard(WindowHandle);

impl ClipboardBackend for WindowClipboard {
    fn text(&self) -> Option<String> {
        self.0.clipboard_text()
    }

    fn set_text(&self, text: &str) {
        self.0.set_clipboard_text(text);
    }

    fn html(&self) -> Option<String> {
        self.0.clipboard_html()
    }

    fn set_html(&self, html: &str, alt_text: Option<&str>) {
        self.0.set_clipboard_html(html, alt_text);
    }

    fn image(&self) -> Option<elg_platform::ClipboardImage> {
        self.0.clipboard_image()
    }

    fn set_image(&self, image: &elg_platform::ClipboardImage) {
        self.0.set_clipboard_image(image);
    }

    fn files(&self) -> Option<Vec<std::path::PathBuf>> {
        self.0.clipboard_files()
    }

    fn set_files(&self, paths: &[std::path::PathBuf]) {
        self.0.set_clipboard_files(paths);
    }

    fn clear(&self) {
        self.0.clear_clipboard();
    }
}

/// The state the views read belongs to no scope, so it ends with the content.
impl Drop for ViewContent {
    fn drop(&mut self) {
        self.fewer_effects.dispose();
        self.color_scheme.dispose();
        self.reduced_motion.dispose();
        self.text_scale.dispose();
        self.safe_area_insets.dispose();

        #[cfg(feature = "hotreload")]
        if let Some(patching) = &mut self.patching {
            if let Some(timer) = patching.clear.take() {
                timer.cancel();
            }
            patching.status.dispose();
        }
    }
}

impl ViewContent {
    /// Content that shows `view` in the environment of a window.
    pub fn new(view: View) -> Self {
        let mut environment = EnvironmentValues::new();

        let color_scheme = without_scope(|| State::new(elg_ui::ColorScheme::Light));
        let reduced_motion = without_scope(|| State::new(false));
        let text_scale = without_scope(|| State::new(1.0_f32));
        let safe_area_insets = without_scope(|| State::new(SafeAreaInsets::ZERO));

        environment.set::<ColorSchemeKey>(color_scheme);
        environment.set::<ReducedMotionKey>(reduced_motion);
        environment.set::<DynamicTypeScaleKey>(text_scale);
        environment.set::<SafeAreaInsetsKey>(safe_area_insets);

        Self {
            view,
            environment,
            tree: TreeRef::new(),
            mount: None,
            events: None,
            text_input: None,
            wake_at: None,
            fonts: None,
            clipboard: ClipboardHandle::new(),
            fewer_effects: without_scope(|| State::new(false)),
            color_scheme,
            reduced_motion,
            text_scale,
            safe_area_insets,
            menu_bar: None,
            menu_bar_drawn: false,
            app_events: AppEvents::default(),
            layer: None,
            access: None,
            transparent: false,
            menu_navigation: false,
            covered_focus: None,
            root: None,
            #[cfg(feature = "hotreload")]
            patching: None,
        }
    }

    /// Content that shows what `root` makes, a function of the app that is called each time the view
    /// is made, and that is patched while the app runs when it is built with the `hotreload` feature
    /// and run by `dx serve --hot-patch`: the view is then made again by the new code, in the same
    /// window, and a badge says how the build went. `root` is called through the patches of
    /// `subsecond`, which only a function that is named (not a closure that holds something) is.
    /// What the app keeps outside the views stays, and what the views kept is made again.
    pub fn from_fn<V: IntoView>(root: impl Fn() -> V + Copy + 'static) -> Self {
        #[cfg(feature = "hotreload")]
        {
            crate::hotreload::connect();

            let status = without_scope(|| State::new(crate::hotreload::PatchStatus::Idle));
            let make: Rc<dyn Fn() -> View> = Rc::new(move || {
                let view = subsecond::call(root).into_view();

                elg_ui::ZStack::new()
                    .alignment(elg_geometry::Alignment::TOP_TRAILING)
                    .child(view)
                    .child(crate::hotreload::status_badge(status))
                    .into_view()
            });
            let mut content = Self::new(make());

            content.root = Some(make);
            content.patching = Some(Patching {
                status,
                patches_seen: crate::hotreload::patches(),
                status_seen: crate::hotreload::status_version(),
                clear: None,
                remounted: false,
            });

            content
        }

        #[cfg(not(feature = "hotreload"))]
        {
            let make: Rc<dyn Fn() -> View> = Rc::new(move || root().into_view());
            let mut content = Self::new(make());

            content.root = Some(make);

            content
        }
    }

    /// Makes the view again, as new code makes it: what was mounted is let go of, and the next frame
    /// mounts the new view in a tree of its own.
    #[cfg(feature = "hotreload")]
    fn remount(&mut self, window: &WindowHandle) {
        let Some(root) = self.root.clone() else {
            return;
        };

        if self.text_input.take().is_some() {
            window.stop_text_input();
        }

        self.mount = None;
        self.events = None;
        self.layer = None;
        self.wake_at = None;
        self.access = None;
        self.tree = TreeRef::new();
        self.view = root();

        if let Some(patching) = &mut self.patching {
            patching.remounted = true;
        }
    }

    /// Whether the code was patched, or what the server said changed, since this looked: the view is
    /// then made again and the badge is told. True when there is a frame to draw.
    #[cfg(feature = "hotreload")]
    fn follow_patches(&mut self, window: &WindowHandle) -> bool {
        let Some(patching) = &mut self.patching else {
            return false;
        };
        let mut redraw = false;

        if let Some(status) = crate::hotreload::status_since(&mut patching.status_seen) {
            let reloaded = matches!(status, crate::hotreload::PatchStatus::Reloaded(_));
            let badge = patching.status;

            badge.set(status);
            redraw = true;

            if let Some(old) = patching.clear.take() {
                old.cancel();
            }

            // As the host of modules does: "Reloaded" goes after 2.5 seconds, and an error stays.
            patching.clear = reloaded.then(|| {
                elg_reactive::after(2.5, move || {
                    if matches!(badge.get(), crate::hotreload::PatchStatus::Reloaded(_)) {
                        badge.set(crate::hotreload::PatchStatus::Idle);
                    }
                })
            });
        }

        let patches = crate::hotreload::patches();

        if patches != patching.patches_seen {
            patching.patches_seen = patches;
            self.remount(window);
            redraw = true;
        }

        redraw
    }

    /// The same content, with no background drawn: where the view does not draw, the window is
    /// see-through, as a popup's is around its panel.
    pub fn transparent(mut self) -> Self {
        self.transparent = true;

        self
    }

    /// The same content, in which the arrow keys, Home and End move focus among the views that take
    /// it, as in a menu.
    pub fn menu_navigation(mut self) -> Self {
        self.menu_navigation = true;

        self
    }

    /// The same content in `environment` instead of the default one.
    pub fn with_environment(mut self, mut environment: EnvironmentValues) -> Self {
        if !environment.contains::<ColorSchemeKey>() {
            environment.set::<ColorSchemeKey>(self.color_scheme);
        }

        self.environment = environment;

        self
    }

    /// Mounts the view, with the focus of the window in its environment, and makes what routes
    /// the input to it.
    fn mount(&mut self, fonts: Option<Fonts>, window: &WindowHandle) -> ElementId {
        if let Some(mount) = &self.mount {
            return mount.root();
        }

        self.connect_clipboard(window);

        let focus = FocusManager::new(&self.tree);
        let mut environment = self.environment.clone();

        environment.set::<FocusKey>(Some(focus.clone()));
        environment.set::<ClipboardKey>(self.clipboard.clone());
        environment.set::<FewerEffectsKey>(self.fewer_effects);
        environment.set::<PopupHostKey>(window.popup_host());
        environment.set::<MenuBarKey>(self.menu_bar.as_ref().map(|(bar, _)| bar.clone()));
        environment.set::<WindowKey>(WindowRef::new(Rc::new(window.clone())));

        if let Some((_, app)) = &self.menu_bar {
            environment.set::<AppKey>(Some(app.clone()));
        }

        // The app's fonts, unless the content was made with others.
        if let Some(fonts) = fonts.filter(|_| environment.get::<FontsKey>().is_none()) {
            environment.set::<FontsKey>(Some(fonts));
        }

        self.fonts = environment
            .get::<FontsKey>()
            .map(|fonts| (fonts.clone(), fonts.library().epoch()));

        // What floats, such as a popover, is shown in a layer above the view.
        // The menus of the app are a bar in the window where the system has none.
        let content = match &self.menu_bar {
            Some((bar, _)) if self.menu_bar_drawn => bar.wrap(self.view.clone()),
            _ => self.view.clone(),
        };
        // A popup that a disabled view opened is disabled as that is, and the app around it is not.
        let outside = environment.clone();
        let content =
            window_layer(content).environment::<DisabledKey>(move || outside.get::<DisabledKey>());

        environment.set::<DisabledKey>(false);

        let view = self.app_events.around(content);
        let opened_from = environment.get::<OpenedFromKey>();
        let mount = Mount::new(&self.tree, &view, environment);
        let root = mount.root();
        let mut layer = root;

        while FloatingLayer::of_window(&self.tree, layer).is_none()
            && let Some(inside) = self.tree.children(layer).first()
        {
            layer = *inside;
        }

        let mut events = EventDispatcher::new(&self.tree, layer, focus);

        events.set_menu_navigation(self.menu_navigation);
        events.set_opened_from(opened_from);
        events.set_keymap(self.app_events.keymap());

        self.events = Some(events);
        self.mount = Some(mount);
        self.layer = Some(layer);

        root
    }

    /// The layer that is above the view, once that is mounted.
    fn layer(&self) -> Option<FloatingLayer> {
        FloatingLayer::of_window(&self.tree, self.layer?)
    }

    /// What the items that were chosen in the bar ask of the app and of this window.
    fn serve_bar_requests(&mut self, window: &WindowHandle) -> bool {
        let Some((bar, _)) = &self.menu_bar else {
            return false;
        };
        let requests = bar.take_requests();

        self.serve_requests(window, requests)
    }

    /// What `requests` ask of the app and of this window.
    fn serve_requests(&mut self, window: &WindowHandle, requests: Vec<MenuRequest>) -> bool {
        let mut redraw = false;

        for request in requests {
            match request {
                MenuRequest::Quit => {
                    if let Some((_, app)) = &self.menu_bar {
                        app.quit();
                    }
                }
                // The key goes to the view with focus, as if it were typed: not as a shortcut again.
                MenuRequest::Key(shortcut) => {
                    if let Some(events) = &mut self.events {
                        let mut event = KeyEvent::new(KeyKind::Down, shortcut.key);

                        event.modifiers = shortcut.modifiers;
                        redraw |= events.key(event);
                        redraw |= events.key(KeyEvent {
                            kind: KeyKind::Up,
                            ..event
                        });
                    }
                }
                MenuRequest::Command(command) => {
                    if let Some(events) = &mut self.events {
                        redraw |= events.command(&command);
                    }
                }
                MenuRequest::Minimize => window.minimize(),
                MenuRequest::Zoom => window.toggle_maximized(),
                MenuRequest::CloseWindow => window.close(),
            }
        }

        if let Some(text) = self.events.as_mut().and_then(EventDispatcher::take_copied) {
            window.set_clipboard_text(&text);
        }

        redraw
    }

    /// Gives what reads the clipboard the window to read it through.
    fn connect_clipboard(&self, window: &WindowHandle) {
        if !self.clipboard.is_connected() {
            self.clipboard
                .connect(Rc::new(WindowClipboard(window.clone())));
        }
    }

    /// Turns the platform's text input on or off to follow the view that has focus, tells it the
    /// text is a secret or not, and where it is.
    fn follow_text_input(&mut self, window: &WindowHandle) {
        let Some(events) = &self.events else {
            return;
        };
        let wanted = events.focus().text_input();

        if wanted == self.text_input {
            return;
        }

        let before = self.text_input;

        self.text_input = wanted;

        match wanted {
            None => window.stop_text_input(),
            Some(now) => {
                // A text that becomes a secret, or stops being one, is another kind of input.
                if before.is_none_or(|before| before.secure != now.secure) {
                    if before.is_some() {
                        window.stop_text_input();
                    }

                    window.start_text_input(now.secure);
                }

                if let Some((area, cursor)) = now.area
                    && before.and_then(|before| before.area) != now.area
                {
                    window.set_text_input_area(area, cursor);
                }
            }
        }
    }
}

impl WindowContent for ViewContent {
    fn build(&mut self, request: &FrameRequest) -> Built {
        elg_core::elg_zone!("content build (mount, update, layout, paint)");

        // What the device draws, which views read; effects that read it run before the next frame.
        if self.fewer_effects.peek() != request.fewer_effects {
            self.fewer_effects.set(request.fewer_effects);
            flush_effects();
        }

        // The scheme of the system, where it says; light where it does not.
        let scheme = if request.dark_mode == Some(true) {
            elg_ui::ColorScheme::Dark
        } else {
            elg_ui::ColorScheme::Light
        };

        if self.color_scheme.peek() != scheme {
            self.color_scheme.set(scheme);
            flush_effects();
        }

        if self.reduced_motion.peek() != request.reduced_motion {
            self.reduced_motion.set(request.reduced_motion);
            flush_effects();
        }

        if self.text_scale.peek().to_bits() != request.text_scale.to_bits() {
            self.text_scale.set(request.text_scale);
            flush_effects();
        }

        let safe_area = request.safe_area_insets.sanitized();
        if self.safe_area_insets.peek() != safe_area {
            self.safe_area_insets.set(safe_area);
            flush_effects();
        }

        // Images are not decoded larger than the device takes.
        if let Some(side) = request.max_texture_side {
            elg_ui::set_max_texture_side(side);
        }

        // Mounted here, inside the run, so that what its bodies and effects throw is the app's.
        let root = {
            elg_core::elg_zone!("mount");

            self.mount(request.fonts.clone(), &request.window)
        };
        let background = if let Some(own) = request.background {
            own
        } else if self.transparent || request.see_through {
            elg_paint::Color::CLEAR
        } else {
            self.environment.color(ThemeColor::Background)
        };
        let size = Size::new(request.size.width, request.size.height);
        let _reduced_motion = ReducedMotionScope::new(self.reduced_motion.peek());
        let frame = build_frame(&self.tree, root, size, request.scale, background);

        // Making the frame is what changed things to show: it needs no frame of its own.
        self.tree.take_changed();
        self.wake_at = frame.wake_at;

        // What is under the pointer may be different now that things are somewhere else, or are
        // drawn somewhere else, as when they animate.
        if let Some(events) = &mut self.events {
            events.revalidate();
        }

        Built {
            scene: crate::window::faded(frame.scene, request.opacity),
            animating: frame.animating,
        }
    }

    fn sheet_since(&self, since: u64) -> Option<elg_ui::SheetInFront> {
        self.layer()?.sheet_since(since)
    }

    fn set_inlays(&mut self, inlays: Vec<elg_ui::Inlay>) {
        if let Some(layer) = self.layer() {
            layer.set_inlays(inlays);
        }
    }

    fn set_covered(&mut self, covered: bool) {
        let Some(events) = &mut self.events else {
            return;
        };

        if covered {
            events.pointer_left();

            let focus = events.focus();

            self.covered_focus = Some(focus.save());
            focus.focus(None, false, false);
        } else if let Some(saved) = self.covered_focus.take() {
            let focus = events.focus();

            // Where it was, unless focus went somewhere on its own since.
            if focus.focused().is_none() {
                focus.give_back(&saved);
            }
        }
    }

    fn natural_size(
        &mut self,
        fonts: Option<Fonts>,
        window: &WindowHandle,
        limit: Option<Size>,
    ) -> Option<Size> {
        let root = self.mount(fonts, window);
        let proposal = elg_geometry::ProposedSize {
            width: limit.map(|limit| limit.width),
            height: limit.map(|limit| limit.height),
        };

        Some(self.tree.size_that_fits(root, proposal))
    }

    fn input(&mut self, window: &WindowHandle, event: &InputEvent) -> bool {
        self.connect_clipboard(window);

        let Some(events) = &mut self.events else {
            return false;
        };

        let mut redraw = events.input(event);

        // A key that no view wanted is a shortcut of the menus, unless it repeats.
        if let InputEvent::Key {
            pressed: true,
            key,
            modifiers,
            repeat: false,
        } = event
            && !events.consumed()
            && let Some((bar, _)) = &self.menu_bar
        {
            redraw |= bar.choose_shortcut(&KeyboardShortcut {
                key: *key,
                modifiers: *modifiers,
            });
        }

        if let Some(text) = events.take_copied() {
            window.set_clipboard_text(&text);
        }

        redraw
    }

    fn update(&mut self, window: &WindowHandle) -> bool {
        self.connect_clipboard(window);

        #[cfg(feature = "hotreload")]
        if self.follow_patches(window) {
            flush_effects();

            return true;
        }

        let Some(events) = &mut self.events else {
            return false;
        };

        // What the effects of the turn made disabled lets go, and what that does is seen.
        flush_effects();

        let mut redraw = events.release_disabled();

        flush_effects();

        // The menu that it was chosen in is closed by now, and focus is back where it was.
        redraw |= self.serve_bar_requests(window);

        let Some(events) = &mut self.events else {
            return redraw;
        };

        if events
            .next_deadline()
            .is_some_and(|due| due <= seconds_now())
        {
            redraw |= events.tick();
        }

        // A caret that blinks.
        if self.wake_at.is_some_and(|due| due <= seconds_now()) {
            self.wake_at = None;
            redraw = true;
        }

        self.follow_text_input(window);

        redraw
    }

    fn next_deadline(&self) -> Option<f64> {
        let events = self
            .events
            .as_ref()
            .and_then(EventDispatcher::next_deadline);

        match (events, self.wake_at) {
            (Some(events), Some(wake)) => Some(events.min(wake)),
            (events, wake) => events.or(wake),
        }
    }

    fn drags_window_at(&self, point: elg_geometry::Point) -> bool {
        self.events
            .as_ref()
            .is_some_and(|events| events.drags_window_at(point))
    }

    fn drag_areas(&self) -> Vec<elg_geometry::Rect> {
        self.events
            .as_ref()
            .map_or_else(Vec::new, EventDispatcher::drag_areas)
    }

    fn cursor(&self) -> Option<Cursor> {
        let events = self.events.as_ref()?;

        events
            .pointer_inside()
            .then(|| cursor_of(events.pointer_style()))
    }

    fn inspected(&self) -> Option<elg_ui::InspectedTree> {
        self.mount
            .as_ref()
            .map(|mount| elg_ui::InspectedTree::new(&self.tree, mount.root()))
    }

    fn take_remounted(&mut self) -> bool {
        #[cfg(feature = "hotreload")]
        if let Some(patching) = &mut self.patching {
            return std::mem::take(&mut patching.remounted);
        }

        false
    }

    fn accessibility(
        &mut self,
        title: &str,
        size: (f32, f32),
    ) -> Option<elg_platform::AccessSnapshot> {
        let root = self.mount.as_ref()?.root();
        let focused = self
            .events
            .as_ref()
            .and_then(|events| events.focus().focused());
        let tree = elg_ui::build_accessibility_tree(
            &self.tree,
            root,
            title,
            Size::new(size.0, size.1),
            focused,
        );
        let snapshot = tree.snapshot();

        self.access = Some(tree);

        Some(snapshot)
    }

    fn perform_accessibility(
        &mut self,
        target: u64,
        action: &elg_platform::AccessibilityAction,
    ) -> bool {
        let (Some(mount), Some(events), Some(tree)) = (&self.mount, &self.events, &self.access)
        else {
            return false;
        };

        elg_ui::perform_access_request(
            &self.tree,
            mount.root(),
            events.focus(),
            tree,
            target,
            action,
        )
    }

    fn attach_menu_bar(&mut self, bar: &MenuBar, app: &AppHandle, drawn: bool) {
        self.menu_bar = Some((bar.for_window(), app.clone()));
        self.menu_bar_drawn = drawn;
    }

    fn attach_events(&mut self, events: &AppEvents) {
        self.app_events = events.clone();
    }

    fn key_taken(&self) -> KeyTaken {
        self.events
            .as_ref()
            .map_or(KeyTaken::ByView, EventDispatcher::key_taken)
    }

    fn serve_menu_requests(&mut self, window: &WindowHandle, requests: Vec<MenuRequest>) -> bool {
        self.serve_requests(window, requests)
    }

    fn changed(&mut self) -> bool {
        if self.mount.is_none() {
            return false;
        }

        // A font whose data came later: what was measured and drawn without its glyphs is not right.
        if let Some((fonts, seen)) = &mut self.fonts {
            let epoch = fonts.library().epoch();

            if epoch != *seen {
                *seen = epoch;

                self.tree.invalidate_all_layout();
            }
        }

        self.tree.take_changed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use elg_ui::{Rectangle, ViewExt};
    use std::cell::Cell;

    thread_local! {
        static MADE: Cell<u32> = const { Cell::new(0) };
    }

    fn root() -> impl IntoView {
        MADE.set(MADE.get() + 1);

        Rectangle.frame(10.0, 10.0)
    }

    #[test]
    fn content_from_a_function_makes_the_view_when_it_is_made() {
        MADE.set(0);

        let content = ViewContent::from_fn(root);

        assert_eq!(MADE.get(), 1);
        assert!(content.root.is_some());
    }

    #[cfg(feature = "hotreload")]
    #[test]
    fn a_patch_makes_the_view_again_and_nothing_else_does() {
        use dioxus_devtools::{DevserverMsg, HotReloadMsg};

        let _turn = crate::hotreload::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        MADE.set(0);

        let mut content = ViewContent::from_fn(root);
        let window = WindowHandle::none();

        assert!(!content.follow_patches(&window), "nothing was patched");
        assert_eq!(MADE.get(), 1);

        let patch = DevserverMsg::HotReload(HotReloadMsg {
            jump_table: Some(crate::hotreload::empty_table()),
            for_pid: Some(1),
            ..HotReloadMsg::default()
        });

        crate::hotreload::handle(patch, 1, &mut |_| Ok(()));

        assert!(content.follow_patches(&window));
        assert_eq!(MADE.get(), 2, "the root was called again, by the new code");
        assert!(!content.follow_patches(&window), "once for each patch");
    }

    #[cfg(feature = "hotreload")]
    #[test]
    fn reloaded_leaves_the_badge_after_a_moment_and_an_error_does_not() {
        use crate::hotreload::PatchStatus;
        use dioxus_devtools::{DevserverMsg, HotReloadMsg};

        let _turn = crate::hotreload::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        elg_core::set_time_override(Some(100.0));

        let mut content = ViewContent::from_fn(root);
        let window = WindowHandle::none();
        let status = content.patching.as_ref().expect("patching").status;
        let patch = |pid| {
            DevserverMsg::HotReload(HotReloadMsg {
                jump_table: Some(crate::hotreload::empty_table()),
                for_pid: Some(pid),
                ms_elapsed: 9,
                ..HotReloadMsg::default()
            })
        };

        crate::hotreload::handle(patch(1), 1, &mut |_| Ok(()));
        content.follow_patches(&window);

        assert_eq!(status.get(), PatchStatus::Reloaded(9));

        elg_reactive::run_due_timers(101.0);

        assert_eq!(status.get(), PatchStatus::Reloaded(9));

        elg_reactive::run_due_timers(103.0);

        assert_eq!(status.get(), PatchStatus::Idle);

        // An error stays until something else is said.
        crate::hotreload::handle(DevserverMsg::FullReloadFailed, 1, &mut |_| Ok(()));
        content.follow_patches(&window);
        elg_reactive::run_due_timers(200.0);

        assert!(matches!(status.get(), PatchStatus::Failed(_)));

        elg_core::set_time_override(None);
    }
}

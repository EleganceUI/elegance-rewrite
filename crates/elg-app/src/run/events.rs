//! Events of the window system: focus, closing and the system controls.

use super::*;

impl Run<'_> {
    pub(super) fn deliver(&mut self, event: Event) {
        match event {
            Event::Quit => self.quit = true,
            Event::Wake => {}
            Event::Exposed(window) => {
                self.mark_dirty(window);
                self.mark_exposed(window);
            }
            // The display is ready for the next frame: the gate of the window is open.
            Event::FrameDue(window) => {
                if let Some(live) = self.live.iter_mut().find(|w| w.id == window) {
                    // Counted by `ELG_PROFILE` by what the tick finds: a frame that waits for it, or none (the window
                    // was not shown, or its frame was answered as not presented and the gate spaced).
                    if live.gate.is_waiting() {
                        elg_core::elg_zone!("count: gate opened by the tick");
                    } else {
                        elg_core::elg_zone!("count: tick that no frame was waiting for");
                    }

                    live.gate.open();
                }
            }
            Event::Resized { window, .. } | Event::ScaleChanged { window, .. } => {
                // The size as told by a resize; after a change of scale, what the window has.
                let told = match event {
                    Event::Resized { pixel_size, .. } => Some(pixel_size),
                    _ => self
                        .platform
                        .as_deref()
                        .and_then(|platform| platform.window(window))
                        .map(|window| window.pixel_size()),
                };

                if let Some(size) = told {
                    self.note_size(window, size);
                }

                self.mark_dirty(window);
                self.replace_popups_of(window);
                self.refresh_monitor(window);
            }
            Event::DarkModeChanged { window, .. } => {
                self.mark_dirty(window);
                self.refresh_accent();
            }
            Event::ReducedMotionChanged { window, .. }
            | Event::TextScaleChanged { window, .. }
            | Event::SafeAreaInsetsChanged { window, .. } => {
                self.mark_dirty(window);
            }
            Event::FocusChanged { window, focused } => self.focus_changed(window, focused),
            // What is placed relative to a window is put again where it is.
            Event::Moved(window) => {
                self.replace_popups_of(window);
                self.refresh_monitor(window);
            }
            Event::VisibilityChanged { window, visible } => {
                self.mailbox.post_command(RenderCommand::SetVisible {
                    window: render_id(window),
                    visible,
                });

                if visible {
                    self.mark_dirty(window);
                } else {
                    self.close_popups_near(window);
                }
            }
            Event::FullscreenChanged { window, fullscreen } => {
                if let Some(live) = self.live.iter().find(|w| w.id == window && !w.closed) {
                    live.state.fullscreen.reported(fullscreen);
                }
            }
            Event::MaximizedChanged { window, maximized } => {
                if let Some(live) = self.live.iter().find(|w| w.id == window && !w.closed) {
                    live.state.facts.set_maximized(maximized);
                }
            }
            Event::Input { window, event } => self.deliver_input(window, event),
            Event::CloseRequested(window) => {
                // What the system asks of a popup is what the user closing it is.
                match self.popup_close_of(window) {
                    Some(on_close) => {
                        run_app_code(AppCode::EventHandler, || on_close());
                    }
                    None => self.ask_to_close(window),
                }
            }
            Event::AccessibilityRequested(window) => {
                if let Some(index) = self
                    .live_index(window)
                    .filter(|i| self.live[*i].popup.is_none())
                {
                    self.live[index].access_active = true;
                    self.live[index].access_given = None;
                    self.give_accessibility(index);
                }
            }
            Event::AccessibilityEnded(window) => {
                if let Some(index) = self.live_index(window) {
                    self.live[index].access_active = false;
                    self.live[index].access_given = None;
                }
            }
            Event::AccessRequested {
                window,
                target,
                action,
            } => self.perform_accessibility(window, target, &action),
            Event::MenuChosen { window, id } => self.menu_chosen(window, id),
            Event::OpenUrls(urls) => self.deliver_open_urls(&urls),
            Event::OpenFiles(paths) => self.deliver_open_files(&paths),
        }
    }

    fn deliver_open_urls(&self, urls: &[String]) {
        if urls.is_empty() {
            return;
        }

        let handlers = self.app.open_urls_handlers.borrow().clone();

        for handler in handlers {
            run_app_code(AppCode::EventHandler, || {
                if let Ok(mut callback) = handler.try_borrow_mut() {
                    callback(urls);
                }
            });
        }
    }

    fn deliver_open_files(&self, paths: &[std::path::PathBuf]) {
        if paths.is_empty() {
            return;
        }

        let handlers = self.app.open_files_handlers.borrow().clone();

        for handler in handlers {
            run_app_code(AppCode::EventHandler, || {
                if let Ok(mut callback) = handler.try_borrow_mut() {
                    callback(paths);
                }
            });
        }
    }

    fn refresh_monitor(&self, window: WindowId) {
        let Some(platform) = self.platform.as_deref() else {
            return;
        };

        self.app.shared.set_monitors(platform.monitors());

        if let Some(live) = self.live.iter().find(|w| w.id == window && !w.closed) {
            let monitor = platform
                .window(window)
                .and_then(|window| window.current_monitor());

            live.state.facts.set_current_monitor(monitor);
        }
    }

    /// What the views that asked for a window do when it is closed, if it is a popup.
    pub(super) fn popup_close_of(&self, window: WindowId) -> Option<Rc<dyn Fn()>> {
        self.live
            .iter()
            .find(|w| w.id == window && !w.closed)
            .and_then(|w| w.popup.as_ref())
            .map(|popup| popup.on_close.clone())
    }

    /// A window of the app gained or lost the keyboard focus, which is looked at once the events of
    /// the turn have all been heard: one window losing it as another gains it is no loss.
    pub(super) fn focus_changed(&mut self, window: WindowId, focused: bool) {
        if let Some(live) = self.live.iter_mut().find(|w| w.id == window && !w.closed) {
            // Only a window that had the focus can lose it: some systems say that one that never
            // had it does not.
            if live.focused && !focused {
                self.focus_lost = true;
            }

            live.focused = focused;
            live.state.facts.set_active(focused);
        }

        // The user may have changed the accent in the settings, and come back.
        if focused {
            self.refresh_accent();
        }
    }

    /// Asks the system for its accent colour (see [`crate::system_accent_color`]).
    pub(super) fn refresh_accent(&self) {
        if let Some(platform) = self.platform.as_deref() {
            crate::accent::refresh(platform);
        }
    }

    /// When none of the windows of the app has the keyboard focus after one lost it, the popups that
    /// a press outside closes go, as the user's going elsewhere is a press outside.
    pub(super) fn check_focus(&mut self) {
        if !std::mem::take(&mut self.focus_lost) || self.live.iter().any(|w| !w.closed && w.focused)
        {
            return;
        }

        let closing: Vec<Rc<dyn Fn()>> = self
            .live
            .iter()
            .filter(|w| !w.closed)
            .filter_map(|w| w.popup.as_ref())
            // What is behind a sheet is shown in the window of the sheet, and stays there with it.
            .filter(|popup| !popup.covered && (popup.dismiss.outside_click || popup.tooltip))
            .map(|popup| popup.on_close.clone())
            .collect();

        for on_close in closing {
            run_app_code(AppCode::EventHandler, || on_close());
        }
    }

    /// What floats near a window that cannot be seen is closed, as the user's: it would stay over
    /// whatever is there.
    pub(super) fn close_popups_near(&mut self, window: WindowId) {
        if self
            .live
            .iter()
            .any(|w| w.id == window && w.popup.is_some())
        {
            return;
        }

        let closing: Vec<Rc<dyn Fn()>> = self
            .live
            .iter()
            .filter(|w| !w.closed)
            .filter_map(|w| w.popup.as_ref())
            .filter(|popup| popup.parent == window && !popup.covered)
            .map(|popup| popup.on_close.clone())
            .collect();

        for on_close in closing {
            run_app_code(AppCode::EventHandler, || on_close());
        }
    }

    /// Asks each window whose content covers its title bar where the controls of the system over it
    /// are, and tells the views that read it if that is not where they were.
    pub(super) fn refresh_system_controls(&self) {
        for live in &self.live {
            if live.closed || live.state.facts.title_bar() != elg_platform::TitleBar::Integrated {
                continue;
            }

            let platform = self.platform.as_deref();

            if let Some(window) = platform.and_then(|platform| platform.window(live.id)) {
                live.state
                    .facts
                    .set_controls(window.system_controls_frame());
            }
        }
    }
}

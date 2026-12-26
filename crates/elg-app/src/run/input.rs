//! Input to a window: the pointer, the keys, and the frame of a custom title bar.

use super::*;

impl Run<'_> {
    /// Gives what the user did to the window's content, as an event handler.
    pub(super) fn deliver_input(&mut self, window: WindowId, mut event: InputEvent) {
        let Some(index) = self.live.iter().position(|w| w.id == window && !w.closed) else {
            return;
        };

        // Its window is still seen for a moment after a sheet has opened in front of it.
        if self.live[index]
            .popup
            .as_ref()
            .is_some_and(|popup| popup.covered)
        {
            return;
        }

        self.live[index].event_since.get_or_insert_with(seconds_now);
        self.note_pointer(index, &event);

        // The text that a key makes comes right after it. Where the key was a shortcut, nothing is typed with it.
        if std::mem::take(&mut self.key_taken) != KeyTaken::ByView
            && matches!(event, InputEvent::TextCommit(_))
        {
            return;
        }

        let modal = self.top_menu().is_some();

        // F7 (or Ctrl+F12, which some desktops take for themselves) shows or hides the overlay of frame
        // times, in every window, unless disabled on the App or while a modal menu is open.
        if self.app.perf_overlay.get()
            && !modal
            && let InputEvent::Key {
                pressed: true,
                key,
                modifiers,
                repeat: false,
            } = &event
            && !modifiers.alt
            && !modifiers.super_key
            && match key {
                elg_platform::Key::Function(7) => !modifiers.control,
                elg_platform::Key::Function(12) => modifiers.control,
                _ => false,
            }
        {
            self.toggle_perf_overlay();

            return;
        }

        // F12 is the inspector's, before it is anyone else's.
        let inspectable = self.live[index].content.inspected().is_some();

        if self.live[index].popup.is_none()
            && self.inspector.key(
                window,
                &event,
                inspectable || self.inspector.is_tool(window),
                modal,
            )
        {
            return;
        }

        if self.press_on_joined(window, &event) {
            let source = match event {
                InputEvent::PointerButton { source, .. } => source,
                _ => PointerSource::Mouse,
            };

            self.live[index].swallowing_press = Some(source);

            return;
        }

        if self.menus_take(window, &event) {
            return;
        }

        if self.dismiss_popups(window, &event) {
            // What closed the popup is not for the window it landed in, as with what floats in it.
            if let InputEvent::PointerButton {
                pressed: true,
                source,
                ..
            } = event
            {
                self.live[index].swallowing_press = Some(source);
            }

            return;
        }

        // While an element is being picked, a press is the pick's, and not the window's.
        if let Some(press) = self.inspector.pointer(window, &event) {
            if press {
                let source = match event {
                    InputEvent::PointerButton { source, .. } => source,
                    _ => PointerSource::Mouse,
                };

                self.live[index].swallowing_press = Some(source);
            }

            return;
        }

        if self.press_on_frame(index, &event) {
            return;
        }

        if let Some(swallowed) = self.live[index].swallowing_press {
            match event {
                InputEvent::PointerMoved {
                    source: PointerSource::Touch,
                    ..
                } if swallowed == PointerSource::Touch => return,
                InputEvent::PointerButton { pressed: false, .. }
                | InputEvent::PointerCancel { .. } => {
                    self.live[index].swallowing_press = None;

                    return;
                }
                _ => {}
            }
        }

        // A wheel that is not fine and has Shift held scrolls across, as it does in a browser.
        if let InputEvent::Scroll {
            dx,
            dy,
            precise: false,
            modifiers,
            ..
        } = &mut event
            && modifiers.shift
            && *dx == 0.0
        {
            std::mem::swap(dx, dy);
        }

        // Handlers that start animations see the time of the event.
        set_frame_time(seconds_now());

        let mut needs_frame = false;
        // What is behind a menu or a popover scrolls and is not hovered: it is not told where the pointer goes from
        // there, and what was under it would stay hovered.
        let unhovered = modal
            && self.live[index].popup.is_none()
            && matches!(
                event,
                InputEvent::Scroll { .. } | InputEvent::Magnify { .. } | InputEvent::Rotate { .. }
            );

        {
            let _defer = DeferEffects::new();
            let live = &mut self.live[index];
            let handle = live.handle.clone();

            if let InputEvent::Drop(drop) = &event {
                live.state.facts.note_drop(drop);
            }

            run_app_code(AppCode::EventHandler, || {
                needs_frame = live.content.input(&handle, &event);

                if unhovered {
                    needs_frame |= live.content.input(&handle, &InputEvent::PointerLeft);
                }
            });
        }

        self.note_key(index, &event);
        flush_effects();

        if needs_frame {
            self.live[index].dirty = true;
        }
    }

    /// Notes who took the key that the content of a window was given.
    pub(super) fn note_key(&mut self, index: usize, event: &InputEvent) {
        self.key_taken = if matches!(event, InputEvent::Key { pressed: true, .. }) {
            self.live[index].content.key_taken()
        } else {
            KeyTaken::ByView
        };
    }

    /// Notes where the pointer is, and forgets a press that was taken whose release never came: a
    /// system that moves or resizes a window with the pointer may keep the release.
    pub(super) fn note_pointer(&mut self, index: usize, event: &InputEvent) {
        let live = &mut self.live[index];

        match event {
            InputEvent::PointerMoved { position, .. } => live.pointer = Some(*position),
            InputEvent::PointerLeft => live.pointer = None,
            InputEvent::PointerButton {
                pressed, position, ..
            } => {
                live.pointer = Some(*position);

                if *pressed {
                    live.swallowing_press = None;
                }
            }
            _ => {}
        }
    }

    /// What the window is now, for the frame the app gave it.
    pub(super) fn frame_now(&self, index: usize) -> Option<FrameNow> {
        let live = &self.live[index];
        let window = self.platform.as_deref()?.window(live.id)?;
        let (width, height) = window.pixel_size();
        let scale = window.scale();
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };

        Some(FrameNow {
            size: (width as f32 / scale, height as f32 / scale),
            maximized: window.is_maximized(),
            fullscreen: live.state.fullscreen.read(),
        })
    }

    /// A press of the left button on an edge or a drag area of a window that has a frame of the
    /// app's is the window system's to move or resize by, and not the content's: it is taken here,
    /// and so is its release. Returns whether it was taken.
    pub(super) fn press_on_frame(&mut self, index: usize, event: &InputEvent) -> bool {
        let InputEvent::PointerButton {
            pressed: true,
            position,
            button: PointerButton::Left,
            clicks,
            source,
            ..
        } = event
        else {
            return false;
        };

        if *source == PointerSource::Touch {
            return false;
        }

        if self.live[index].popup.is_some() {
            return false;
        }

        let Some(now) = self.frame_now(index) else {
            return false;
        };

        let live = &self.live[index];
        let action = live.frame.press(*position, *clicks, &now, |point| {
            live.content.drags_window_at(point)
        });
        let Some(action) = action else {
            return false;
        };

        let id = live.id;

        if let Some(window) = self.platform().window(id) {
            match action {
                PressAction::Resize(edge) => window.request_drag_resize(edge),
                PressAction::Move => {
                    if !window.uses_drag_areas() {
                        window.request_drag_move();
                    }
                }
                // What the person set for a double press of a title bar, where the system has a setting.
                PressAction::ToggleMaximized => match window.title_bar_double_click() {
                    elg_platform::controls::DoubleClick::Maximize => {
                        window.request_toggle_maximize()
                    }
                    elg_platform::controls::DoubleClick::Minimize => window.request_minimize(),
                    elg_platform::controls::DoubleClick::Nothing => {}
                },
            }
        }

        self.live[index].swallowing_press = Some(*source);

        true
    }

    /// The cursor of a window: the shape of the edge that the pointer is on, if the app gave the
    /// window a frame and it is on one, and else what the content wants.
    pub(super) fn cursor_of(&self, index: usize) -> Option<elg_platform::Cursor> {
        let live = &self.live[index];

        if let Some(point) = live.pointer
            && live.popup.is_none()
            && let Some(now) = self.frame_now(index)
            && let Some(edge) = live.frame.edge_at(point, &now)
        {
            return Some(edge.cursor());
        }

        live.content.cursor()
    }
}

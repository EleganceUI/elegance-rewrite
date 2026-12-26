//! Posting frames to the render thread, and what comes back of them.

use super::*;

/// How long the refresh rate of a window's screen is taken to be what it was last said to be, in
/// seconds.
const REFRESH_ASK_INTERVAL: f64 = 1.0;

/// How long the thread of a window waits for the image of a frame that it is to show in step with a change of the
/// window (`Window::frames_in_step`), while the window system waits for it in turn. Past it the image is shown when it
/// comes, in a later turn, and the window system goes on with the image it has.
const IN_STEP_TIMEOUT: Duration = Duration::from_millis(50);

impl Run<'_> {
    /// Builds the frame of a window and posts it.
    pub(super) fn post_frame(&mut self, index: usize) {
        let id = self.live[index].id;
        // Whether the window was already animating before this frame is built: tells the perf
        // overlay whether a long gap since the previous frame is a real stutter or idle waiting.
        let continuous = self.live[index].animating;

        // What a frame is asked for is cleared first, so that building it can ask again.
        self.live[index].dirty = false;
        self.live[index].state.frame_requested.set(false);

        if self.live[index].popup.is_some() {
            self.fit_popup(index);
        }

        let Some(request) = self.request_for(index, id) else {
            return;
        };

        // What floats near the window and is behind a sheet in it is a part of its frame.
        let inlays_animate = self.build_inlays(index, request.scale);

        self.tell_refresh_rate(index, id);
        self.live[index].last_built = Some(seconds_now());

        let mut built: Option<Built> = None;
        let started = seconds_now();

        {
            elg_core::elg_zone!("build frame");

            // Effects written to while a frame is built wait until it is built.
            let _defer = DeferEffects::new();
            let live = &mut self.live[index];

            run_app_code(AppCode::Body, || {
                built = Some(live.content.build(&request));
            });
        }

        let build_seconds = seconds_now() - started;

        let Some(mut built) = built else {
            // The content threw: no frame this time, and it is asked again when it is next needed.
            return;
        };

        // Record frame build and hold timings before capturing the inspector snapshot so the
        // Performance tab sees this frame's build time immediately.
        let now = seconds_now();
        let refresh_only = self.perf.take_refresh_only(render_id(id).0);
        let since = self.live[index].event_since.take();
        let since = (!refresh_only).then_some(since).flatten();

        if !refresh_only {
            self.perf.note_built(render_id(id).0, build_seconds, now);

            // What the frame waited before its build began, for a change that came while the window
            // was held back for the tick of its display or for the spacing of frames.
            if let Some(since) = since {
                self.perf.note_held(render_id(id).0, started - since);
            }
        }

        let hertz = self.live[index]
            .refresh_told
            .map_or(60.0, |milli| milli as f32 / 1000.0);

        // What the inspector says of the frame, and what it marks in it.
        {
            elg_core::elg_zone!("inspector marks");

            if self.inspector.take_perf_clear() {
                self.perf.clear_history();
            }

            let perf = (self.inspector.target() == Some(id))
                .then(|| self.perf.snapshot(render_id(id).0, hertz, now));

            self.inspector.on_target_frame(
                id,
                &mut built.scene,
                crate::inspector::TargetFrame {
                    build_seconds,
                    animating: built.animating,
                    window_size: request.size,
                    pixel_size: request.pixel_size,
                    now,
                    perf,
                },
            );
        }

        // The overlay of frame times is drawn over the rest, after the inspector's marks.
        // Not over a popup, which is small and is not the window.
        if self.perf.enabled() && self.live[index].popup.is_none() {
            let fonts = self.app.fonts.borrow().clone();
            let commands =
                self.perf
                    .commands(render_id(id).0, fonts.as_ref(), request.scale, hertz, now);

            built.scene.commands.extend(commands);
        }

        self.tell_background(index, built.scene.background);

        let damage_fading = self.inspector.has_active_damage(id, now);
        let live = &mut self.live[index];

        live.animating = built.animating || damage_fading || inlays_animate;

        let mut frame = WindowFrame::new(
            render_id(id),
            request.pixel_size,
            request.scale,
            Arc::new(built.scene),
        );

        frame.show_again = std::mem::take(&mut live.exposed);

        // While the window system changes the window and waits, the frame is shown before it goes on: by the render
        // thread, which this thread waits for, or where the window system takes it only from this thread, by this one.
        let (in_step, hand_over, always_hand_over, visible) = self
            .platform
            .as_deref()
            .and_then(|platform| platform.window(id))
            .map_or((false, false, false, false), |window| {
                let in_step = window.frames_in_step();
                // The first frame of a window that is not shown yet is held where the window shows it as it is shown.
                let first = window.hands_first_frame_over();
                let always = window.hands_all_frames_over();
                let visible = window.visible();

                (
                    in_step,
                    always || (in_step && window.hands_frames_over()) || first,
                    always,
                    visible,
                )
            });

        let step_resize =
            always_hand_over && visible && live.last_presented_size != Some(request.pixel_size);

        frame.hand_over = hand_over;

        if always_hand_over && !live.hand_over_told {
            live.hand_over_told = true;
            self.mailbox.post_command(RenderCommand::SetHandOver {
                window: render_id(id),
                hand_over: true,
            });
        }

        elg_core::elg_zone!("post the frame");

        let mut closed_gate = false;

        // A window that the display's clock paces asks for its next tick before the frame is posted, so that the
        // window system ties it to the present of this frame, and no frame is built until it comes.
        if live.display_clock {
            if !live.clock_told {
                live.clock_told = true;
                self.mailbox.post_command(RenderCommand::SetClocked {
                    window: render_id(id),
                    clocked: true,
                });
            }

            // The tick is asked for, and waited for, only for a window that is shown. The frame of one that is not (the
            // first of a popup, which is shown once that is drawn) makes no commit, so a callback that is asked for
            // stays pending and the window system holds back the redraw that showing the window brings: the window is
            // never drawn again and stays empty. And a tick that was not asked for does not come: the next frame, the
            // one that shows the window, would wait for the time of the tick to be up. That frame is held for the
            // spacing of frames only, as one that shows nothing is.
            let shown = self
                .platform
                .as_deref()
                .and_then(|p| p.window(id))
                .is_some_and(|window| {
                    let shown = window.visible();

                    if shown {
                        window.expect_frame_due();
                    }

                    shown
                });

            if shown {
                // A gate that is still waiting was let through by its time: no tick and no answer came.
                if live.gate.is_waiting() {
                    elg_core::elg_zone!("count: gate opened by its time");
                }

                live.gate.close(seconds_now());
                closed_gate = true;

                // The answer that the frame was not presented is what opens the gate, and it is wanted at once.
                self.mailbox.wake_for_results(true);
            } else {
                live.gate.space(seconds_now(), super::frame_spacing(live));
            }
        }

        if live.state.presentation.borrow().has_callbacks() {
            // Ensure the render thread wakes the host when this frame finishes so `on_presented`
            // callbacks do not stall under `Pacing::Driven` on non-display-clock platforms.
            self.mailbox.wake_for_results(true);
        }

        live.frame_before = live.last_frame;
        live.last_frame = self.mailbox.post_frame(frame);

        let posted = live.last_frame;

        live.unpresented_gate_frame = (closed_gate && hand_over).then_some(posted);

        // Answered, or replaced by a newer frame that is answered, within a few frames.
        live.posted_sizes
            .push_back((live.last_frame, request.pixel_size));

        while live.posted_sizes.len() > 64 {
            live.posted_sizes.pop_front();
        }

        self.perf.note_posted(crate::perf_overlay::PostedFrame {
            window: render_id(id).0,
            sequence: live.last_frame,
            refresh_only,
            event_since: since,
            build_started: started,
            continuous,
            refresh_hz: hertz,
        });

        live.state.presentation.borrow_mut().posted(live.last_frame);

        self.note_joined(id, posted);

        self.posted_a_frame = true;

        if in_step || step_resize {
            self.show_in_step(id, posted, request.pixel_size, hand_over);
        }
    }

    /// Whether this is the window system's handling of a change of a window, which commits what was shown at its end.
    fn in_change(&self) -> bool {
        self.in_step_change.get()
    }

    /// Waits for the render thread to draw and show the frame `sequence` of the window, while the window system waits
    /// with the change it made; with `hand_over`, the render thread holds the image, and it is presented here, on the
    /// thread of the window.
    fn show_in_step(
        &mut self,
        id: WindowId,
        sequence: u64,
        pixel_size: (u32, u32),
        hand_over: bool,
    ) {
        elg_core::elg_zone!("show a frame in step with the window");

        let drawn = self.wait_render(sequence, IN_STEP_TIMEOUT);

        if !drawn {
            elg_core::elg_zone!("count: frame in step not drawn in time");
        }

        if !hand_over {
            return;
        }

        // Only present an image that matches this resize's size and sequence: after a timeout, an
        // older held image would commit a stale buffer onto Wayland's already-updated viewport.
        let image = self.thread.as_ref().and_then(|thread| {
            thread.take_held_if(render_id(id), |held| {
                held.pixel_size() == pixel_size && held.sequence() >= sequence
            })
        });

        match (&image, drawn) {
            (Some(_), _) => {
                elg_core::elg_zone!("count: frame in step shown with the window");
            }
            (None, true) => {
                elg_core::elg_zone!("count: frame in step drawn with no image to show");
            }
            (None, false) => {}
        }

        if let Some(image) = image {
            let size = image.pixel_size();
            image.present();

            if let Some(index) = self.live_index(id) {
                self.live[index].last_presented_size = Some(size);
                self.live[index].unpresented_gate_frame = None;
            }

            // Outside the window system's handling of a change, the image is committed now, with the window as it is.
            if !self.in_change() {
                self.platform().commit_shown();
            }
        }
    }

    /// Tells the window system the colour of the window's frames, when it changed, for it to show where the window has
    /// no frame (as it opens and closes). Not of a window that shows what is behind it.
    fn tell_background(&mut self, index: usize, background: elg_paint::Color) {
        let live = &mut self.live[index];

        if live.see_through || live.background_told == Some(background) {
            return;
        }

        live.background_told = Some(background);

        let id = live.id;

        if let Some(window) = self.platform().window(id) {
            window.set_background(background);
        }
    }

    /// Shows a window, and presents the first frame that the render thread held for it to be shown with
    /// (`Window::hands_first_frame_over`) at once after, before the window system composes it.
    pub(super) fn show_window(&mut self, id: WindowId) {
        let held = self
            .thread
            .as_ref()
            .and_then(|thread| thread.take_held(render_id(id)));

        if let Some(window) = self.platform().window(id) {
            window.show();
        }

        if let Some(image) = held {
            let size = image.pixel_size();
            image.present();

            if let Some(index) = self.live_index(id) {
                self.live[index].last_presented_size = Some(size);
                self.live[index].unpresented_gate_frame = None;
            }

            self.platform().commit_shown();
        }
    }

    /// Presents what the render thread holds for the windows and nothing waited for: an image that came after its wait
    /// was over, or that the render thread drew again of its own for a window whose frames are handed over.
    pub(super) fn present_held(&mut self) {
        let Some(thread) = self.thread.as_ref() else {
            return;
        };

        type ExpectedSize = (usize, RenderId, Option<(u32, u32)>);

        let expected: Vec<ExpectedSize> = (0..self.live.len())
            .filter(|&i| !self.live[i].closed)
            .map(|i| (i, render_id(self.live[i].id), self.expected_pixel_size(i)))
            .collect();
        let mut skipped: Vec<(usize, u64)> = Vec::new();

        // Only present images that still match their window's current size so a frame drawn before
        // a resize never commits onto a resized Wayland viewport.
        let held = thread.take_held_matching(|window, image| {
            let Some(&(index, _, size)) = expected.iter().find(|(_, id, _)| *id == window) else {
                return false;
            };

            if size == Some(image.pixel_size()) {
                true
            } else {
                skipped.push((index, image.sequence()));
                false
            }
        });

        for (index, seq) in skipped {
            self.live[index].dirty = true;

            if seq > 0 && self.live[index].unpresented_gate_frame == Some(seq) {
                self.live[index].unpresented_gate_frame = None;
                self.live[index].gate.open();
            }
        }

        if held.is_empty() {
            return;
        }

        for (window, image) in held {
            let size = image.pixel_size();
            image.present();

            if let Some(&(index, _, _)) = expected.iter().find(|(_, id, _)| *id == window) {
                self.live[index].last_presented_size = Some(size);
                self.live[index].unpresented_gate_frame = None;
            }
        }

        self.platform().commit_shown();
    }

    /// The pixel size a live window's next image is drawn at: a popup's own placed size, or the
    /// window's surface size.
    fn expected_pixel_size(&self, index: usize) -> Option<(u32, u32)> {
        let id = self.live[index].id;
        let window = self.platform.as_deref()?.window(id)?;
        let scale = window.scale();
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };

        let size = match &self.live[index].popup {
            Some(popup) => (
                (popup.frame.2 * scale - 0.01).ceil().max(1.0) as u32,
                (popup.frame.3 * scale - 0.01).ceil().max(1.0) as u32,
            ),
            None => window.pixel_size(),
        };

        Some(size)
    }

    /// Tells the render thread how often the screen of the window refreshes, when that has changed, so
    /// that it paces the frames of a window being resized.
    ///
    /// The screen is asked at most once in `REFRESH_ASK_INTERVAL`, not for each frame: what it says
    /// changes only when the window goes to another screen or the screen changes its mode, and asking
    /// can cost (on Windows it reads the display's settings). A time and no event, as a window that
    /// goes to another screen is not told on every system (Wayland says nothing of it).
    fn tell_refresh_rate(&mut self, index: usize, id: WindowId) {
        elg_core::elg_zone!("refresh rate");

        let now = seconds_now();
        let asked = self.live[index].refresh_asked;

        if asked.is_some_and(|asked| now - asked < REFRESH_ASK_INTERVAL) {
            return;
        }

        self.live[index].refresh_asked = Some(now);

        let rate = self
            .platform()
            .window(id)
            .and_then(|window| window.refresh_millihertz());

        if rate.is_none() || rate == self.live[index].refresh_told {
            return;
        }

        self.live[index].refresh_told = rate;

        if let Some(millihertz) = rate {
            self.mailbox.post_command(RenderCommand::SetRefreshRate {
                window: render_id(id),
                millihertz,
            });
        }
    }

    pub(super) fn request_for(&mut self, index: usize, id: WindowId) -> Option<FrameRequest> {
        elg_core::elg_zone!("frame request");

        let (pixel_size, scale, dark_mode, reduced_motion, text_scale, safe_area_insets) = {
            let window = self.platform().window(id)?;

            (
                window.pixel_size(),
                window.scale(),
                window.dark_mode(),
                window.reduced_motion(),
                window.text_scale(),
                window.safe_area_insets(),
            )
        };

        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };

        // A popup is drawn at the size it was put at, whether the window system has made it that
        // size yet or not.
        let (pixel_size, safe_area_insets) = match &self.live[index].popup {
            Some(popup) => (
                (
                    (popup.frame.2 * scale - 0.01).ceil().max(1.0) as u32,
                    (popup.frame.3 * scale - 0.01).ceil().max(1.0) as u32,
                ),
                elg_geometry::SafeAreaInsets::ZERO,
            ),
            None => (pixel_size, safe_area_insets),
        };

        Some(FrameRequest {
            window: self.live[index].handle.clone(),
            size: Size::new(pixel_size.0 as f32 / scale, pixel_size.1 as f32 / scale),
            scale,
            pixel_size,
            time: seconds_now(),
            fonts: self.app.fonts.borrow().clone(),
            dark_mode,
            reduced_motion,
            text_scale,
            safe_area_insets,
            fewer_effects: self
                .thread
                .as_ref()
                .and_then(RenderThread::effects)
                .is_some_and(|effects| effects == elg_render::gpu::Effects::Fewer),
            max_texture_side: self
                .thread
                .as_ref()
                .and_then(RenderThread::max_texture_side),
            see_through: self.live[index].draws_clear,
            background: self.live[index].background,
            opacity: self.live[index].opacity,
        })
    }

    /// Hands what the render thread reported to the windows' callbacks.
    pub(super) fn collect_results(&mut self) {
        elg_core::elg_zone!("collect render results");

        let waiting = self
            .live
            .iter()
            .any(|w| w.state.presentation.borrow().waiting() || w.gate.is_waiting());

        let mut results = Vec::new();

        self.mailbox.take_results(&mut results, waiting);

        for result in results {
            let index = self
                .live
                .iter()
                .position(|w| render_id(w.id) == result.window);
            let posted = index.and_then(|index| self.posted_size(index, result.sequence));

            if result.outcome == elg_render::FrameOutcome::Presented
                && let (Some(index), Some(posted)) = (index, posted)
            {
                self.note_size_behind(index, posted, result.timings.shown_at_micros);
            }

            let window = index.map(|index| &self.live[index]);

            if result.outcome == elg_render::FrameOutcome::Presented {
                let now = seconds_now();
                self.perf
                    .note_shown(result.window.0, result.sequence, result.timings, now);

                if let Some(index) = index {
                    let target_id = self.live[index].id;
                    if self.inspector.target() == Some(target_id) {
                        let hertz = self.live[index]
                            .refresh_told
                            .map_or(60.0, |milli| milli as f32 / 1000.0);
                        let snapshot = self.perf.snapshot(result.window.0, hertz, now);
                        self.inspector.on_target_presented(target_id, snapshot, now);
                    }
                }
            } else {
                self.perf.note_not_shown(result.window.0, result.sequence);
            }

            if let Some(window) = window {
                window
                    .state
                    .presentation
                    .borrow_mut()
                    .resulted(result.sequence, result.outcome);
            }

            // A frame that was not presented has no tick to come: the gate it closed does not wait for one, and is
            // held for the spacing of frames from now, so that a window that goes on asking for frames that show
            // nothing is not built as fast as the two threads can answer each other.
            if let Some(index) = index
                && result.outcome != elg_render::FrameOutcome::Presented
                && self.live[index].last_frame == result.sequence
                && self.live[index].gate.is_waiting()
            {
                elg_core::elg_zone!("count: gate spaced after a frame that was not presented");

                let spacing = super::frame_spacing(&self.live[index]);

                self.live[index].unpresented_gate_frame = None;
                self.live[index].gate.space(seconds_now(), spacing);
            }
        }
    }

    /// The size, in pixels, of the frame `sequence` of the window at `index`, if it is known; the sizes of
    /// that frame and of those posted before it are forgotten, as their answers are given.
    fn posted_size(&mut self, index: usize, sequence: u64) -> Option<(u32, u32)> {
        let sizes = &mut self.live[index].posted_sizes;
        let mut found = None;

        while let Some(&(posted, size)) = sizes.front() {
            if posted > sequence {
                break;
            }

            sizes.pop_front();

            if posted == sequence {
                found = Some(size);
            }
        }

        found
    }

    /// The window with `id` has a size of `size` pixels, as this thread is told of it now.
    pub(super) fn note_size(&mut self, id: WindowId, size: (u32, u32)) {
        let Some(live) = self.live.iter_mut().find(|w| w.id == id) else {
            return;
        };

        live.sizes.push_back((seconds_now(), size));

        while live.sizes.len() > SIZES_KEPT {
            live.sizes.pop_front();
        }
    }

    /// An image of `posted` pixels was shown in the window at `index`, `shown_at_micros` on the clock of
    /// `seconds_now`: says how far that was behind the size the window had then. The window system stretches an
    /// image that is not the size of the window until one is, so this is how much it had to stretch.
    ///
    /// The size is the last this thread had been told of by the moment the image was shown, which is what it can
    /// know: the window system may have sent a newer one that was not read yet, so an image can have been further
    /// behind than this says. (A size read when the answer is taken would add the sizes that came after the image
    /// was shown, which it was not behind.) A popup is drawn at the size it is put at and not at the size the
    /// window has yet, so it is not measured.
    fn note_size_behind(&mut self, index: usize, posted: (u32, u32), shown_at_micros: u64) {
        let live = &self.live[index];

        if live.popup.is_some() {
            return;
        }

        // An image with no time to it is taken to have been shown now.
        let shown_at = match shown_at_micros {
            0 => seconds_now(),
            micros => micros as f64 / 1_000_000.0,
        };
        let Some(behind) = behind_at(&live.sizes, posted, shown_at) else {
            return;
        };

        self.perf.note_size_behind(render_id(live.id).0, behind);

        // A plot counts each time it is made: the count is of the images shown behind their window.
        if behind > 0 {
            elg_core::profile::plot(
                "frame size behind the window (pixels, shown as ms)",
                i64::from(behind) * 1000,
            );
        }
    }

    /// Shows or hides the overlay in every window: each is drawn again to have it, or lose it.
    pub(super) fn toggle_perf_overlay(&mut self) {
        self.perf.toggle(seconds_now());
        self.perf
            .set_adapter(self.thread.as_ref().and_then(|thread| thread.adapter()));

        for window in &self.live {
            window.state.frame_requested.set(true);
        }
    }

    /// Draws every window again when the overlay has new numbers for them.
    pub(super) fn tick_perf_overlay(&mut self) {
        let now = seconds_now();

        if self.inspector.take_perf_clear() {
            self.perf.clear_history();
        }

        if let Some(target_id) = self.inspector.wants_idle_perf(now)
            && let Some(index) = self.live_index(target_id)
        {
            let hertz = self.live[index]
                .refresh_told
                .map_or(60.0, |milli| milli as f32 / 1000.0);
            let snapshot = self.perf.snapshot(render_id(target_id).0, hertz, now);

            self.inspector.on_target_presented(target_id, snapshot, now);
        }

        if self.perf.tick(now) {
            for window in &self.live {
                // A window that has nothing else to do is drawn again only for the numbers.
                let idle =
                    !window.dirty && !window.animating && !window.state.frame_requested.get();

                if idle {
                    self.perf.mark_refresh_only(render_id(window.id).0);
                }

                window.state.frame_requested.set(true);
            }
        }
    }

    /// Whether a callback can be called, or one asked from a callback waits for a turn of its own.
    pub(super) fn presented_pending(&self) -> bool {
        !self.closed_calls.is_empty()
            || self.live.iter().any(|w| {
                let presentation = w.state.presentation.borrow();

                presentation.ready() || presentation.deferred()
            })
    }

    /// Calls the callbacks that have an answer, those of closed windows first. `closed_only`: only
    /// those, as the run ends.
    pub(super) fn run_presented(&mut self, closed_only: bool) -> bool {
        let mut calls = std::mem::take(&mut self.closed_calls);

        if !closed_only {
            for window in &self.live {
                window
                    .state
                    .presentation
                    .borrow_mut()
                    .take_ready(&mut calls);
            }
        }

        let any = !calls.is_empty();

        call_presented(&mut calls);

        any
    }

    pub(super) fn handle_errors(&mut self) {
        elg_core::elg_zone!("handle errors");

        let slot = self.app.error_handler.clone();

        let ended = handle_app_errors(&mut |exception, code| {
            // Taken out while it runs, so that it can set another handler.
            let Some(mut handler) = slot.borrow_mut().take() else {
                return ErrorAction::Resume;
            };

            let answer = handler(&AppError::of(exception, code));

            let replaced = slot.borrow().is_some();

            if !replaced {
                *slot.borrow_mut() = Some(handler);
            }

            answer
        });

        if let Some(error) = ended
            && self.exit_error.is_none()
        {
            self.exit_error = Some(error);
            self.quit = true;
        }
    }
}

/// How many sizes of a window are kept: at a thousand resizes a second, half a second of them.
const SIZES_KEPT: usize = 512;

/// The size the window had at `at` seconds: the newest of `sizes` (oldest first, each with when it was told) that
/// is not after it. None when `at` is before them all.
fn size_at(sizes: &std::collections::VecDeque<(f64, (u32, u32))>, at: f64) -> Option<(u32, u32)> {
    sizes
        .iter()
        .rev()
        .find(|(told, _)| *told <= at)
        .map(|(_, size)| *size)
}

/// How far behind its window an image of `posted` pixels that was shown at `shown_at` seconds was: by the size the
/// window had then, not the one it has now. None when that is not known.
fn behind_at(
    sizes: &std::collections::VecDeque<(f64, (u32, u32))>,
    posted: (u32, u32),
    shown_at: f64,
) -> Option<u32> {
    size_at(sizes, shown_at).map(|window| size_behind(posted, window))
}

/// How many pixels, along the side that is further off, an image of `frame` size is from a window of `window` size.
fn size_behind(frame: (u32, u32), window: (u32, u32)) -> u32 {
    frame.0.abs_diff(window.0).max(frame.1.abs_diff(window.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_a_window_had_when_an_image_was_shown_is_not_a_size_that_came_after() {
        let sizes: std::collections::VecDeque<(f64, (u32, u32))> =
            [(1.0, (300, 200)), (2.0, (310, 200)), (3.0, (330, 200))].into();

        assert_eq!(
            size_at(&sizes, 0.5),
            None,
            "before the first it is not known"
        );
        assert_eq!(size_at(&sizes, 1.0), Some((300, 200)));
        assert_eq!(size_at(&sizes, 2.5), Some((310, 200)));
        assert_eq!(size_at(&sizes, 9.0), Some((330, 200)));

        // An image of 310 shown at 2.5 was the size of its window, though the window is 330 by the time the
        // answer is read; one of 300 shown then was 10 behind.
        assert_eq!(behind_at(&sizes, (310, 200), 2.5), Some(0));
        assert_eq!(behind_at(&sizes, (300, 200), 2.5), Some(10));
        assert_eq!(behind_at(&sizes, (310, 200), 0.5), None);
        assert_eq!(
            size_behind((310, 200), (330, 200)),
            20,
            "what reading it later would have said"
        );
    }

    #[test]
    fn an_image_of_the_windows_size_is_not_behind_and_one_of_another_size_is_by_the_larger_difference()
     {
        assert_eq!(size_behind((300, 200), (300, 200)), 0);
        assert_eq!(size_behind((300, 200), (303, 200)), 3);
        assert_eq!(size_behind((300, 200), (300, 190)), 10);
        // Along both sides: the larger. Smaller or larger than the window alike.
        assert_eq!(size_behind((300, 200), (296, 215)), 15);
        assert_eq!(size_behind((0, 0), (u32::MAX, 1)), u32::MAX);
    }
}

//! Popups that are shown in the window they float near, while a sheet is in front of them there.
//!
//! The window of a popup is above the one that it floats near, and so above a sheet that opens in that one later. Until
//! the sheet has gone, the popup is a part of its parent instead: its content stays as it is, what it draws goes into
//! the frames of the parent, under the sheet, and its own window is hidden. Nothing that the user does is for it as
//! long as the sheet is open.
//!
//! Two windows do not change in the same refresh of the screen. As a popup goes from one to the other both show it for
//! a moment, in the same place, so that it is never missing.

use super::*;
use elg_geometry::Point;

/// How long both windows show a popup, in seconds: two refreshes of a slow screen, and some.
const OVERLAP: f64 = 0.04;

/// How long until it is looked at again whether a frame is drawn, in seconds.
const NOT_DRAWN_YET: f64 = 0.01;

impl Run<'_> {
    /// Has the popups that a sheet is in front of shown by their parents, and those that none is in front of any more
    /// by their own windows.
    pub(super) fn join_popups(&mut self) {
        let mut covered_changed = false;
        let mut closing: Vec<OnClose> = Vec::new();

        // A popup comes after its parent: one that floats near another popup goes where that one goes.
        for index in 0..self.live.len() {
            let live = &self.live[index];
            let Some(popup) = live.popup.as_ref().filter(|_| !live.closed) else {
                continue;
            };
            let on_close = popup.on_close.clone();
            let (id, near, since, was_covered) =
                (live.id, popup.parent, popup.since, popup.covered);
            let Some(parent) = self.live_index(near) else {
                continue;
            };

            if !self
                .platform()
                .window(id)
                .is_some_and(|window| window.can_hide())
            {
                continue;
            }

            let sheet = self.live[parent].content.sheet_since(since);
            let above = self.live[parent].popup.as_ref();
            let covered = sheet.is_some_and(|sheet| !sheet.leaving)
                || above.is_some_and(|above| above.covered);
            let joins = sheet.is_some() || above.is_some_and(PopupLive::draws_in_parent);
            let near_window = above.is_none();
            let seen = self.floats_over_something(near);

            if covered != was_covered {
                covered_changed = true;
                self.set_covered(index, covered);

                // It was kept only for the sheet (`close_popups_near`). What floats near it goes with it.
                if !covered && !seen && near_window {
                    closing.push(on_close);
                }
            }

            self.go_between(index, parent, joins, seen, sheet.map(|sheet| sheet.sheet));
        }

        for on_close in closing {
            run_app_code(AppCode::EventHandler, || on_close());
        }

        if covered_changed {
            flush_effects();
        }
    }

    /// Whether the window can be seen that `window` is, or that it floats near if it is a popup.
    fn floats_over_something(&self, window: WindowId) -> bool {
        let mut at = window;

        while let Some(popup) = self
            .live
            .iter()
            .find(|w| w.id == at)
            .and_then(|w| w.popup.as_ref())
        {
            at = popup.parent;
        }

        self.platform
            .as_deref()
            .and_then(|platform| platform.window(at))
            .is_some_and(|window| window.visible())
    }

    fn set_covered(&mut self, index: usize, covered: bool) {
        let _defer = DeferEffects::new();
        let live = &mut self.live[index];

        if let Some(popup) = &mut live.popup {
            popup.covered = covered;
        }

        run_app_code(AppCode::EventHandler, || live.content.set_covered(covered));

        live.dirty = true;
    }

    /// Moves a popup on between its own window and its parent, to which it goes if it `joins`, under `under`. Its own
    /// window comes back only while the one that it floats over is `seen`.
    fn go_between(
        &mut self,
        index: usize,
        parent: usize,
        joins: bool,
        seen: bool,
        under: Option<u64>,
    ) {
        let now = seconds_now();
        let id = self.live[index].id;
        let Some(popup) = &mut self.live[index].popup else {
            return;
        };

        match popup.shown_in {
            ShownIn::Own if !joins => return,
            ShownIn::Own | ShownIn::Parting(_) if joins => {
                popup.shown_in = ShownIn::Joining(None);
                popup.under = under;
            }
            // Its own window is still there.
            ShownIn::Joining(_) if !joins => popup.shown_in = ShownIn::Parting(now),
            ShownIn::Parent if !joins => {
                if seen {
                    self.give_own_window_back(index);
                }

                // Its parent goes on showing it for now, as it was.
                return;
            }
            ShownIn::Parting(due) if now >= due => {
                popup.shown_in = ShownIn::Own;
                popup.drawn = Drawn::default();
            }
            ShownIn::Joining(Some((first, due))) if now >= due => {
                if self.mailbox.is_done(first) {
                    popup.shown_in = ShownIn::Parent;

                    if let Some(window) = self.platform().window(id) {
                        window.hide();
                    }
                } else {
                    popup.shown_in = ShownIn::Joining(Some((first, now + NOT_DRAWN_YET)));
                }

                return;
            }
            _ if joins && popup.under != under => popup.under = under,
            _ => return,
        }

        self.live[index].dirty = true;
        self.live[parent].dirty = true;
    }

    /// Shows the window of a popup again, with a frame of what is in it now.
    fn give_own_window_back(&mut self, index: usize) {
        let id = self.live[index].id;

        if let Some(popup) = &mut self.live[index].popup {
            // Its parent may have moved.
            popup.stale = true;
            popup.shown_in = ShownIn::Parting(f64::INFINITY);
        }

        if let Some(window) = self.platform().window(id) {
            window.show_unseen();
        }

        self.post_frame(index);

        let last = self.live[index].last_frame;

        self.wait_render(last, self.app.first_frame_timeout.get());
        self.show_window(id);

        if let Some(popup) = &mut self.live[index].popup {
            popup.shown_in = ShownIn::Parting(seconds_now() + OVERLAP);
        }
    }

    /// The window of a popup that its parent shows has no frames: what changed in it is for the parent's next one.
    pub(super) fn pass_changes_up(&mut self) {
        for index in (0..self.live.len()).rev() {
            let live = &self.live[index];

            if live.closed || !live.draws_in_parent() || !live.has_changes() {
                continue;
            }

            if let Some(popup) = &live.popup {
                self.mark_dirty(popup.parent);
            }
        }
    }

    /// Gives the content of a window what the window shows of the popups near it, for the frame that is about to be
    /// built at `scale`. Whether something in them animates.
    pub(super) fn build_inlays(&mut self, index: usize, scale: f32) -> bool {
        let id = self.live[index].id;
        let mut animating = false;
        let mut inlays = Vec::new();

        for popup in 0..self.live.len() {
            let live = &self.live[popup];
            let near = live
                .popup
                .as_ref()
                .is_some_and(|popup| popup.parent == id && popup.shown_in != ShownIn::Own);

            if live.closed || !near {
                continue;
            }

            if live.draws_in_parent() {
                animating |= self.build_for_parent(popup, scale);
            }

            if let Some(popup) = &mut self.live[popup].popup {
                // On the pixel that its own window is put at.
                let on_pixel = |at: f32| (at * scale).round() / scale;
                let origin = Point::new(on_pixel(popup.frame.0), on_pixel(popup.frame.1));

                inlays.push(popup.drawn.inlay(popup.under, origin));
            }
        }

        self.live[index].content.set_inlays(inlays);

        animating
    }

    /// Builds what a popup shows, if that changed, at the scale of the window that shows it. Whether it animates.
    fn build_for_parent(&mut self, index: usize, scale: f32) -> bool {
        if !self.live[index].wants_a_frame() {
            return false;
        }

        let id = self.live[index].id;

        self.live[index].dirty = false;
        self.live[index].state.frame_requested.set(false);
        self.live[index].event_since = None;
        self.fit_popup(index);

        let inlays_animate = self.build_inlays(index, scale);
        let Some(mut request) = self.request_for(index, id) else {
            return false;
        };

        if let Some(popup) = &self.live[index].popup {
            let pixels = |side: f32| (side * scale - 0.01).ceil().max(1.0);
            let (width, height) = (pixels(popup.frame.2), pixels(popup.frame.3));

            request.scale = scale;
            request.pixel_size = (width as u32, height as u32);
            request.size = Size::new(width / scale, height / scale);
        }

        let mut built: Option<Built> = None;

        {
            let live = &mut self.live[index];
            let mut tick_animation = None;

            run_app_code(AppCode::Body, || {
                live.content.tick_frame();
                tick_animation = take_flush_animation();
            });

            // Effects written to while it is built wait until it is, and an animated change lays out what it changed.
            let _defer = DeferEffects::new();
            let _animated =
                LayoutAnimationScope::new(tick_animation.or_else(|| live.layout_animation.take()));

            run_app_code(AppCode::Body, || {
                built = Some(live.content.build(&request));
            });
        }

        let live = &mut self.live[index];

        live.last_built = Some(seconds_now());

        // Content that threw is drawn as it was.
        if let (Some(built), Some(popup)) = (built, &mut live.popup) {
            live.animating = built.animating || inlays_animate;
            popup.drawn = Drawn::new(built.scene.commands);
        }

        live.animating
    }

    /// The frame `posted` of a window is the first that has the popups that joined it.
    pub(super) fn note_joined(&mut self, window: WindowId, posted: u64) {
        let due = seconds_now() + OVERLAP;

        for index in 0..self.live.len() {
            let live = &self.live[index];

            if live
                .popup
                .as_ref()
                .is_none_or(|popup| popup.shown_in != ShownIn::Joining(None))
                || self.shown_by(live.id) != window
            {
                continue;
            }

            if let Some(popup) = &mut self.live[index].popup {
                popup.shown_in = ShownIn::Joining(Some((posted, due)));
            }
        }
    }

    /// The window that shows what is in `window`: itself, unless it is a popup that its parent shows.
    fn shown_by(&self, window: WindowId) -> WindowId {
        let mut at = window;

        while let Some(popup) = self
            .live
            .iter()
            .find(|w| w.id == at)
            .and_then(|w| w.popup.as_ref())
            .filter(|popup| popup.draws_in_parent())
        {
            at = popup.parent;
        }

        at
    }

    /// Whether a press is on a popup that the window shows and that no sheet is in front of any more: the sheet is
    /// fading, and the press is neither outside the popup nor for what is behind it.
    pub(super) fn press_on_joined(&self, window: WindowId, event: &InputEvent) -> bool {
        let InputEvent::PointerButton {
            pressed: true,
            position,
            ..
        } = event
        else {
            return false;
        };

        self.live.iter().any(|live| {
            let Some(popup) = live
                .popup
                .as_ref()
                .filter(|popup| !live.closed && !popup.covered && popup.draws_in_parent())
            else {
                return false;
            };
            let (shown_by, (x, y)) = self.text_input_target(live.id);
            let (_, _, width, height) = popup.frame;

            shown_by == window
                && position.0 >= x + POPUP_MARGIN
                && position.1 >= y + POPUP_MARGIN
                && position.0 <= x + width - POPUP_MARGIN
                && position.1 <= y + height - POPUP_MARGIN
        })
    }
}

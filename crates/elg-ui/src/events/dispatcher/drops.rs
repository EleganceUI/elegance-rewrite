//! Files and text dropped on views.

use super::*;

impl EventDispatcher {
    /// What the user drags in from outside the app: the view under the pointer that takes it is
    /// the target, told when it becomes one and when it stops, and gets the drop at its end, with
    /// the place in its own coordinates. Files go to the innermost view that takes files, and text,
    /// when no view takes the files that are there, to the innermost that takes text.
    pub(super) fn drop_event(&mut self, event: &DropEvent) -> bool {
        match event {
            DropEvent::Begin => {
                self.retarget(None);
                self.dropping = DropSession::default();
            }
            DropEvent::Position((x, y)) => {
                self.dropping.location = Point::new(*x, *y);
                self.retarget_here();
            }
            DropEvent::File(path) => {
                self.dropping.files.push(path.clone());
                self.retarget_here();
            }
            DropEvent::Text(text) => {
                self.dropping.text = Some(text.clone());
                self.retarget_here();
            }
            DropEvent::Cancelled => {
                self.retarget(None);
                self.dropping = DropSession::default();
            }
            DropEvent::Complete => self.drop_now(),
        }

        true
    }

    /// The target for what is dragged now, where it is now.
    pub(super) fn retarget_here(&mut self) {
        let found = self.drop_target_at(self.dropping.location);

        self.retarget(found);
    }

    /// Makes `found` the target, and tells the one that was and the one that is.
    pub(super) fn retarget(
        &mut self,
        found: Option<(ElementId, crate::events::drop::DropBinding)>,
    ) {
        let same = match (&self.dropping.target, &found) {
            (Some((before, _)), Some((now, _))) => before == now,
            (None, None) => true,
            _ => false,
        };

        if same {
            // The binding may have changed with the environment: the newest is the one used.
            self.dropping.target = found;

            return;
        }

        let before = std::mem::replace(&mut self.dropping.target, found);

        self.tell_targeted(before.as_ref().map(|(_, binding)| binding), false);
        self.tell_targeted(
            self.dropping
                .target
                .clone()
                .as_ref()
                .map(|(_, binding)| binding),
            true,
        );
    }

    pub(super) fn tell_targeted(
        &self,
        binding: Option<&crate::events::drop::DropBinding>,
        targeted: bool,
    ) {
        if let Some(action) = binding.and_then(|binding| binding.targeted.clone()) {
            run_app_code(AppCode::EventHandler, || action(targeted));
        }
    }

    /// The view under `location` that takes what is dragged: the innermost that takes files if
    /// there are files and one does, else the innermost that takes text.
    pub(super) fn drop_target_at(
        &self,
        location: Point,
    ) -> Option<(ElementId, crate::events::drop::DropBinding)> {
        let ids = self.tree.hit_test(self.root, location);
        let takes = |wants: fn(&crate::events::drop::DropBinding) -> bool| {
            ids.iter().rev().find_map(|id| {
                let binding = self.tree.event_target(*id)?.drop_binding()?;

                wants(&binding).then_some((*id, binding))
            })
        };
        let files = (!self.dropping.files.is_empty())
            .then(|| takes(|binding| binding.files.is_some()))
            .flatten();

        files.or_else(|| {
            self.dropping
                .text
                .is_some()
                .then(|| takes(|binding| binding.text.is_some()))
                .flatten()
        })
    }

    /// The drop is let go: the target is no longer one, and takes what was dropped.
    pub(super) fn drop_now(&mut self) {
        let session = std::mem::take(&mut self.dropping);
        let Some((id, binding)) = session.target else {
            return;
        };

        self.tell_targeted(Some(&binding), false);

        if !self.tree.contains(id) {
            return;
        }

        let Some(fresh) = self.tree.event_target(id).and_then(|t| t.drop_binding()) else {
            return;
        };

        let frame = self.tree.frame(id).unwrap_or_default();
        let local = self.tree.map_to_local(id, session.location);
        let at = Point::new(local.x - frame.x, local.y - frame.y);

        if !session.files.is_empty()
            && let Some(files) = fresh.files
        {
            run_app_code(AppCode::EventHandler, || files(&session.files, at));
        } else if let (Some(text), Some(takes)) = (session.text, fresh.text) {
            run_app_code(AppCode::EventHandler, || takes(&text, at));
        }
    }
}

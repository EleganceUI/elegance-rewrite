//! The layer above the views of a window, where floating content is shown: what a view opens near
//! itself, such as a popover. It is drawn over the content of the window, takes the pointer while
//! something in it closes on a press outside, and closes that on Escape.

use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::events::event_element::handler_ref;
use crate::events::focus::{FocusKey, FocusManager, SavedFocus};
use crate::events::target::EventBinding;
use crate::events::{
    EventHandler, EventResult, KeyEvent, KeyKind, PointerEvent, PointerKind, contains,
};
use crate::floating::opened_at::OpenedAt;
use crate::floating::{FloatingDismiss, FloatingPlacement, FloatingSide, PopupMotion};
use crate::graphics::paint::{DisplayList, translate};
use crate::layout::Layout;
use crate::tree::{ElementId, ElementKind, TreeRef, WeakTreeRef};
use crate::view::transition::ExitingChildren;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_platform::Key;
use elg_reactive::{Scope, untrack};
use elg_render::display::Command;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Fields owned by a panel hosted directly inside this layer (not a container stub).
struct OwnPanel {
    /// The element it is shown near.
    anchor: ElementId,
    placement: FloatingPlacement,
    /// Owns what the content made. Ended before the content is removed.
    scope: Option<Scope>,
    /// For a menu, how many menus are open around it: a menu opened from another is one deeper.
    menu_level: Option<i32>,
    /// Where in the anchor it is near, instead of all of it.
    opened_at: Option<OpenedAt>,
    /// The side of the anchor that it is on since it opened.
    side: Cell<FloatingSide>,
    /// In a container, the entry that the layer of the window has for it.
    stub: Option<u64>,
    motion: Option<PopupMotion>,
    /// Fills the whole window bounds (e.g. a modal sheet or alert with a scrim).
    full_window: bool,
    /// Where focus was before it opened, which gets it back.
    before: Option<SavedFocus>,
    /// Window-space origin for a non-anchored overlay (such as a drag preview) that tracks a point.
    free_position: Option<Rc<Cell<Point>>>,
}

enum EntryKind {
    Own(Box<OwnPanel>),
    /// An entry in the window's layer tracking content shown inside a container layer.
    Hosted,
}

/// One active entry in a floating layer: either a panel owned here or a hosted container stub.
struct LayerEntry {
    token: u64,
    dismiss: FloatingDismiss,
    /// Told that the user closed it. When there is none, closing it removes it.
    dismissed: Option<Rc<dyn Fn()>>,
    /// Whether the pointer reaches it. A tooltip lets it through.
    interactive: bool,
    /// The top of what it shows (owned element or container-hosted element).
    element: ElementId,
    /// Whether what is behind it stays as it is while it is open (sheets/alerts).
    holds_scrolls: bool,
    kind: EntryKind,
}

impl LayerEntry {
    fn own(&self) -> Option<&OwnPanel> {
        match &self.kind {
            EntryKind::Own(panel) => Some(panel),
            EntryKind::Hosted => None,
        }
    }

    fn own_mut(&mut self) -> Option<&mut OwnPanel> {
        match &mut self.kind {
            EntryKind::Own(panel) => Some(panel),
            EntryKind::Hosted => None,
        }
    }

    fn is_hosted(&self) -> bool {
        matches!(self.kind, EntryKind::Hosted)
    }

    fn full_window(&self) -> bool {
        self.own().is_some_and(|panel| panel.full_window)
    }

    fn menu_level(&self) -> Option<i32> {
        self.own().and_then(|panel| panel.menu_level)
    }
}

/// What a view gives the layer to show.
pub(crate) struct NewPanel {
    pub anchor: ElementId,
    pub placement: FloatingPlacement,
    pub dismiss: FloatingDismiss,
    pub dismissed: Option<Rc<dyn Fn()>>,
    pub interactive: bool,
    pub element: ElementId,
    pub scope: Scope,
    pub menu_level: Option<i32>,
    pub opened_at: Option<OpenedAt>,
    pub motion: Option<PopupMotion>,
    pub full_window: bool,
    /// Where focus was before the content was made ([`FloatingLayer::save_focus`]): what is in it can ask for focus as
    /// it is made.
    pub before: Option<SavedFocus>,
}

/// Metadata for a panel that was closed and is still drawn until its motion is over.
#[derive(Clone, Copy)]
struct LeavingMeta {
    token: u64,
    full_window: bool,
}

/// A sheet or an alert in front of what floated in its window before it opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetInFront {
    /// Its name in the layer, for [`Inlay::under`].
    pub sheet: u64,
    /// It is closed, and drawn until its motion is over: nothing is its own any more.
    pub leaving: bool,
}

/// What the layer of a window draws that is not in its tree: content with a window of its own, while it is shown in
/// this one. Copies of it share what is drawn, and two are equal only if they do: to compare what they draw would cost
/// as much as to draw it.
#[derive(Debug, Clone)]
pub struct Inlay {
    /// The sheet that it is drawn under ([`SheetInFront::sheet`]); none to be in front of everything.
    pub under: Option<u64>,
    /// In the points of the window.
    pub commands: Rc<[Command]>,
}

impl PartialEq for Inlay {
    fn eq(&self, other: &Self) -> bool {
        self.under == other.under && Rc::ptr_eq(&self.commands, &other.commands)
    }
}

impl Inlay {
    /// `commands`, made as if they were at the corner of a window, with that corner at `origin`.
    pub fn new(under: Option<u64>, mut commands: Vec<Command>, origin: Point) -> Self {
        translate(&mut commands, origin.x, origin.y);

        Self {
            under,
            commands: commands.into(),
        }
    }
}

struct LayerInner {
    id: Cell<Option<ElementId>>,
    tree: WeakTreeRef,
    /// Own panels and hosted container stubs, oldest first.
    entries: RefCell<Vec<LayerEntry>>,
    next_token: Cell<u64>,
    /// The focus of the window, which a menu takes while it is open.
    focus: RefCell<Option<FocusManager>>,
    /// What is leaving, still drawn: its transition, and when it is over it goes.
    exiting: ExitingChildren<LeavingMeta>,
    /// What is drawn from outside the tree, in the order that it is drawn in.
    inlays: RefCell<Vec<Inlay>>,
    /// A layer of a container: it is within a view, and the window's layer closes what it shows.
    container: bool,
    window: RefCell<Option<FloatingLayer>>,
}

/// The layer of a window, as the views in it reach it.
#[derive(Clone)]
pub struct FloatingLayer(Rc<LayerInner>);

/// The layer of the window that the views below are in.
pub struct FloatingLayerKey;

impl EnvironmentKey for FloatingLayerKey {
    type Value = Option<FloatingLayer>;

    const NAME: &'static str = "elg.floating_layer";

    fn default_value(_: &EnvironmentValues) -> Option<FloatingLayer> {
        None
    }
}

/// How many menus are open around the views below, counting from 0 for the outermost; -1 where
/// none is.
pub struct MenuLevelKey;

impl EnvironmentKey for MenuLevelKey {
    type Value = i32;

    const NAME: &'static str = "elg.menu_level";

    fn default_value(_: &EnvironmentValues) -> i32 {
        -1
    }
}

impl FloatingLayer {
    /// Places the panel of `element` by the side that it is on since it opened, which `place` can choose.
    fn on_its_side(
        &self,
        element: ElementId,
        place: impl FnOnce(&mut FloatingSide) -> Point,
    ) -> Point {
        let entries = self.0.entries.borrow();
        let own = entries
            .iter()
            .find(|entry| !entry.is_hosted() && entry.element == element)
            .and_then(LayerEntry::own);
        let mut side = own.map(|panel| panel.side.get()).unwrap_or_default();
        let origin = place(&mut side);

        if let Some(panel) = own {
            panel.side.set(side);
        }

        origin
    }

    fn new(tree: &TreeRef, container: bool) -> Self {
        Self(Rc::new(LayerInner {
            id: Cell::new(None),
            tree: tree.downgrade(),
            entries: RefCell::new(Vec::new()),
            next_token: Cell::new(1),
            focus: RefCell::new(None),
            exiting: ExitingChildren::default(),
            inlays: RefCell::default(),
            container,
            window: RefCell::new(None),
        }))
    }

    /// Shows `panel` above what is in the layer. Returns the token that removes it.
    pub(crate) fn add(&self, panel: NewPanel) -> u64 {
        // A menu opened at a level closes the menus at that level and deeper.
        if let Some(level) = panel.menu_level {
            self.close_menus_from(level);
        }

        self.take_focus(&panel);

        let token = self.0.next_token.get();

        self.0.next_token.set(token + 1);

        // With a motion it is in a transition, which brings it in.
        let element = match (&panel.motion, self.0.tree.upgrade()) {
            (Some(motion), Some(tree)) => {
                let wrapped = tree.with_transition(panel.element, motion.transition);

                tree.transition_in(wrapped, Some(&motion.animation));

                wrapped
            }
            _ => panel.element,
        };

        if let (Some(tree), Some(id)) = (self.0.tree.upgrade(), self.0.id.get()) {
            tree.attach(id, element);
            tree.invalidate_layout(id);
        }

        if panel.full_window
            && let (Some(focus), Some(before)) = (&*self.0.focus.borrow(), &panel.before)
        {
            focus.move_into(element, before.shows());
        }

        // What a container shows is closed by the window's layer: it has an entry for it.
        let window = self.0.window.borrow().clone();
        let stub = window
            .filter(|_| panel.dismiss.escape || panel.dismiss.outside_click)
            .map(|window| {
                window.add_stub(
                    panel.dismiss,
                    panel.dismissed.clone(),
                    panel.interactive,
                    panel.full_window,
                    panel.element,
                )
            });

        self.0.entries.borrow_mut().push(LayerEntry {
            token,
            dismiss: panel.dismiss,
            dismissed: panel.dismissed,
            interactive: panel.interactive,
            element,
            holds_scrolls: panel.full_window,
            kind: EntryKind::Own(Box::new(OwnPanel {
                anchor: panel.anchor,
                placement: panel.placement,
                scope: Some(panel.scope),
                menu_level: panel.menu_level,
                opened_at: panel.opened_at,
                side: Cell::default(),
                stub,
                motion: panel.motion,
                full_window: panel.full_window,
                before: panel.before,
                free_position: None,
            })),
        });

        token
    }

    /// Shows a non-interactive overlay at `position` in window coordinates (such as a drag
    /// preview) without stealing focus, hit testing, or Escape/outside-click dismissal.
    pub(crate) fn add_overlay(
        &self,
        element: ElementId,
        scope: Scope,
        position: Rc<Cell<Point>>,
    ) -> u64 {
        let token = self.0.next_token.get();

        self.0.next_token.set(token + 1);

        if let (Some(tree), Some(id)) = (self.0.tree.upgrade(), self.0.id.get()) {
            tree.attach(id, element);
            tree.invalidate_layout(id);
        }

        let Some(anchor) = self.0.id.get() else {
            return token;
        };

        self.0.entries.borrow_mut().push(LayerEntry {
            token,
            dismiss: FloatingDismiss {
                outside_click: false,
                escape: false,
                out_of_sight: false,
            },
            dismissed: None,
            interactive: false,
            element,
            holds_scrolls: false,
            kind: EntryKind::Own(Box::new(OwnPanel {
                anchor,
                placement: FloatingPlacement::default(),
                scope: Some(scope),
                menu_level: None,
                opened_at: None,
                side: Cell::default(),
                stub: None,
                motion: None,
                full_window: false,
                before: None,
                free_position: Some(position),
            })),
        });

        token
    }

    /// Requests a layout/repaint pass so pointer-tracking overlays reposition on the next frame.
    pub(crate) fn invalidate_overlay(&self) {
        if let (Some(tree), Some(id)) = (self.0.tree.upgrade(), self.0.id.get()) {
            tree.invalidate_layout(id);
            tree.invalidate_paint(id);
        }
    }

    /// An entry for what a container shows. Returns its token.
    fn add_stub(
        &self,
        dismiss: FloatingDismiss,
        dismissed: Option<Rc<dyn Fn()>>,
        interactive: bool,
        holds_scrolls: bool,
        hosted: ElementId,
    ) -> u64 {
        let token = self.0.next_token.get();

        self.0.next_token.set(token + 1);
        self.0.entries.borrow_mut().push(LayerEntry {
            token,
            dismiss,
            dismissed,
            interactive,
            element: hosted,
            holds_scrolls,
            kind: EntryKind::Hosted,
        });

        token
    }

    /// Updates an open in-layer panel's metadata and reconciles its content view in place inside
    /// its own `Scope`, preserving `TransitionElement` wrapping and panel identity.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update_panel(
        &self,
        token: u64,
        placement: FloatingPlacement,
        dismiss: FloatingDismiss,
        interactive: bool,
        motion: Option<PopupMotion>,
        old_view: &View,
        new_view: &View,
        content_el: ElementId,
        panel_context: &LowerContext,
    ) -> Option<ElementId> {
        use crate::view::update::UpdateOutcome;

        let scope = {
            let mut entries = self.0.entries.borrow_mut();
            let entry = entries
                .iter_mut()
                .find(|entry| !entry.is_hosted() && entry.token == token)?;

            entry.dismiss = dismiss;
            entry.interactive = interactive;

            let panel = entry.own_mut()?;

            panel.placement = placement;
            panel.motion = motion;
            panel.scope.take()
        };

        let scope = scope?;

        let next_el = match scope
            .run(|| untrack(|| new_view.update_outcome(old_view, content_el, 0, panel_context)))
        {
            UpdateOutcome::Updated => content_el,
            UpdateOutcome::Replaced(made) => {
                if let Some(tree) = self.0.tree.upgrade()
                    && let Some(parent) = tree.parent(content_el)
                {
                    tree.replace_child(parent, content_el, made);
                    if let Some(entry) = self
                        .0
                        .entries
                        .borrow_mut()
                        .iter_mut()
                        .find(|entry| !entry.is_hosted() && entry.token == token)
                        && entry.element == content_el
                    {
                        entry.element = made;
                    }
                    made
                } else {
                    content_el
                }
            }
            UpdateOutcome::Failed => {
                if let Some(tree) = self.0.tree.upgrade()
                    && let Some(parent) = tree.parent(content_el)
                {
                    drop(scope);

                    let next_scope = Scope::new();
                    let made = next_scope.run(|| untrack(|| new_view.lower(panel_context)));

                    tree.replace_child(parent, content_el, made);

                    let mut entries = self.0.entries.borrow_mut();

                    if let Some(entry) = entries
                        .iter_mut()
                        .find(|entry| !entry.is_hosted() && entry.token == token)
                    {
                        if entry.element == content_el {
                            entry.element = made;
                        }
                        if let Some(panel) = entry.own_mut() {
                            panel.scope = Some(next_scope);
                        }
                    }

                    if let Some(id) = self.0.id.get() {
                        tree.invalidate_layout(id);
                    }

                    return Some(made);
                }
                content_el
            }
        };

        {
            let mut entries = self.0.entries.borrow_mut();

            if let Some(entry) = entries
                .iter_mut()
                .find(|entry| !entry.is_hosted() && entry.token == token)
                && let Some(panel) = entry.own_mut()
            {
                panel.scope = Some(scope);
            }
        }

        if let (Some(tree), Some(id)) = (self.0.tree.upgrade(), self.0.id.get()) {
            tree.invalidate_layout(id);
        }

        Some(next_el)
    }

    fn remove_stub(&self, token: u64) {
        self.0
            .entries
            .borrow_mut()
            .retain(|entry| !(entry.is_hosted() && entry.token == token));
    }

    /// Ends what the panel shows, and removes it. Content inside that is shown in the layer too is
    /// removed with it, so the panel is out of the list before anything ends.
    pub(crate) fn remove(&self, token: u64) {
        let entry = {
            let mut entries = self.0.entries.borrow_mut();

            entries
                .iter()
                .position(|entry| !entry.is_hosted() && entry.token == token)
                .map(|index| entries.remove(index))
        };

        let Some(LayerEntry {
            element,
            kind: EntryKind::Own(mut panel),
            ..
        }) = entry
        else {
            return;
        };

        if let (Some(stub), Some(window)) = (panel.stub, self.0.window.borrow().clone()) {
            window.remove_stub(stub);
        }

        let focus = self.0.focus.borrow().clone();
        // The keys are for a menu or a sheet that opened since, though nothing in it has focus.
        let is_covered = self.0.entries.borrow().iter().any(|later| {
            later.token > token && (later.menu_level().is_some() || later.full_window())
        });
        let had_focus = focus.as_ref().is_some_and(|focus| match focus.focused() {
            Some(_) => focus.contains_focus(element),
            // One that took focus away from what had it gives it back, and so does one that a press took it from, as the
            // press outside that closes it.
            None => {
                !is_covered
                    && (panel.menu_level.is_some()
                        || panel.full_window
                        || focus.was_last_in(element))
            }
        });

        // What was opened from it, as the sheet of a menu item, gives focus back to where this would have.
        for later in self.0.entries.borrow_mut().iter_mut() {
            if later.token > token
                && let Some(later_panel) = later.own_mut()
                && let Some(before) = &mut later_panel.before
                && before.is_nowhere_or_in(element)
                && let Some(own) = &panel.before
            {
                *before = own.clone();
            }
        }

        // What the content made ends before its elements go.
        drop(panel.scope.take());

        if let Some(tree) = self.0.tree.upgrade() {
            // It goes out with its motion, drawn where it was, and is removed when that is over.
            let animation = panel.motion.as_ref().map(|motion| &motion.animation);

            self.0.exiting.remove_or_exit(
                &tree,
                element,
                animation,
                LeavingMeta {
                    token,
                    full_window: panel.full_window,
                },
            );

            if let Some(id) = self.0.id.get() {
                tree.invalidate_layout(id);
            }
        }

        // Where it was, unless it went somewhere else since.
        if had_focus && let (Some(focus), Some(before)) = (focus, &panel.before) {
            focus.give_back(before);
        }
    }

    /// Closes the menus that are open at `level` and deeper, the deepest first, the way the user
    /// does.
    pub(crate) fn close_menus_from(&self, level: i32) {
        let tokens: Vec<u64> = self
            .0
            .entries
            .borrow()
            .iter()
            .rev()
            .filter(|entry| entry.menu_level().is_some_and(|open| open >= level))
            .map(|entry| entry.token)
            .collect();

        for token in tokens {
            let still_open = self
                .0
                .entries
                .borrow()
                .iter()
                .any(|entry| !entry.is_hosted() && entry.token == token);

            if still_open {
                self.dismiss(token);
            }
        }
    }

    /// Whether something is in front of all that the window shows.
    pub(crate) fn has_sheet(&self) -> bool {
        self.0.entries.borrow().iter().any(LayerEntry::full_window)
    }

    pub(crate) fn follow_focus(&self, focus: Option<FocusManager>) {
        *self.0.focus.borrow_mut() = focus;
    }

    /// Where focus is, for [`NewPanel::before`].
    pub(crate) fn save_focus(&self) -> Option<SavedFocus> {
        self.0.focus.borrow().as_ref().map(FocusManager::save)
    }

    /// Takes focus from what is behind `panel`, if that is a menu or a sheet: the keys are not for that while it is
    /// open. A menu that is opened from another leaves focus on the item that opened it.
    fn take_focus(&self, panel: &NewPanel) {
        let takes = panel.full_window || panel.menu_level == Some(0);

        if takes
            && let Some(focus) = &*self.0.focus.borrow()
            && !focus.contains_focus(panel.element)
        {
            focus.focus(None, false, false);
        }
    }

    /// The sheet or alert that is in front of everything in the window, and what opened since: focus stays in them.
    pub(crate) fn in_front(&self) -> Vec<ElementId> {
        let entries = self.0.entries.borrow();
        let sheet = entries.iter().rposition(LayerEntry::full_window);

        sheet
            .map(|sheet| {
                entries[sheet..]
                    .iter()
                    .filter(|entry| !entry.is_hosted())
                    .map(|entry| entry.element)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The deepest menu that is open: its token, element, and depth.
    fn top_menu(&self) -> Option<(u64, ElementId, i32)> {
        self.0.entries.borrow().iter().rev().find_map(|entry| {
            entry
                .menu_level()
                .map(|level| (entry.token, entry.element, level))
        })
    }

    /// The element of the layer that closes what is shown here: that of the window, also for what a container shows.
    pub(crate) fn closer(&self) -> Option<ElementId> {
        let window = self.0.window.borrow();

        window.as_ref().unwrap_or(self).0.id.get()
    }

    /// The view that the panel whose top is `element` was opened for, where a key that nothing in the panel takes goes
    /// on, and whether the panel is a menu. None for a sheet, which is not about one view.
    pub(crate) fn opener_of(&self, element: ElementId) -> Option<(ElementId, bool)> {
        self.0.entries.borrow().iter().find_map(|entry| {
            let panel = entry.own()?;

            (entry.element == element && !panel.full_window && panel.free_position.is_none())
                .then_some((panel.anchor, panel.menu_level.is_some()))
        })
    }

    /// The top of the deepest menu that is open in the layer.
    pub(crate) fn top_menu_panel(&self) -> Option<ElementId> {
        self.top_menu().map(|(_, element, _)| element)
    }

    /// Whether a menu is open in the layer.
    pub(crate) fn has_menu(&self) -> bool {
        self.top_menu().is_some()
    }

    /// Moves focus among what the deepest menu has that takes it, as the arrow keys do. Returns
    /// whether the key was one of those.
    fn navigate_menu(&self, key: Key) -> bool {
        let focus = self.0.focus.borrow().clone();
        let (Some(focus), Some((_, menu, _)), Some(tree)) =
            (focus, self.top_menu(), self.0.tree.upgrade())
        else {
            return false;
        };

        let order = focus.order(menu);

        if order.is_empty() {
            return false;
        }

        let current = focus
            .focused()
            .and_then(|focused| order.iter().position(|id| *id == focused));
        let next = match (key, current) {
            (Key::Home, _) => order[0],
            (Key::End, _) => order[order.len() - 1],
            (Key::Down, None) => order[0],
            (Key::Up, None) => order[order.len() - 1],
            (Key::Down, Some(index)) => order[(index + 1) % order.len()],
            _ => order[(current.unwrap_or(0) + order.len() - 1) % order.len()],
        };

        focus.focus(Some(next), true, true);
        tree.reveal(next);

        true
    }

    /// The token of the newest panel that a press outside closes, or that Escape closes: of those
    /// shown here and those that containers show.
    fn top(&self, escape: bool) -> Option<u64> {
        self.0
            .entries
            .borrow()
            .iter()
            .filter(|entry| {
                if escape {
                    entry.dismiss.escape
                } else {
                    entry.dismiss.outside_click
                }
            })
            .map(|entry| entry.token)
            .max()
    }

    /// Whether `point`, in the window, is on what is shown from the panel `from` on and is
    /// reached by the pointer.
    fn on_panel(&self, from: u64, point: Point) -> bool {
        let Some(tree) = self.0.tree.upgrade() else {
            return false;
        };

        self.0
            .entries
            .borrow()
            .iter()
            .filter(|entry| entry.token >= from && entry.interactive)
            .filter_map(|entry| {
                let shift = tree.drawn_shift(entry.element);

                tree.frame(entry.element)
                    .map(|frame| frame.translated(shift.x, shift.y))
            })
            .any(|frame| contains(frame, point))
    }

    /// Closes the panel the way the user does: its view is told, and takes it down by its binding,
    /// after the event. A panel nobody follows goes now.
    fn dismiss(&self, token: u64) {
        let found = self
            .0
            .entries
            .borrow()
            .iter()
            .find(|entry| entry.token == token)
            .map(|entry| (entry.is_hosted(), entry.dismissed.clone()));

        match found {
            Some((_, Some(dismissed))) => dismissed(),
            Some((false, None)) => self.remove(token),
            Some((true, None)) => self.remove_stub(token),
            None => {}
        }
    }

    fn is_menu(&self, token: u64) -> bool {
        self.0
            .entries
            .borrow()
            .iter()
            .find(|entry| entry.token == token)
            .is_some_and(|entry| entry.menu_level().is_some())
    }

    /// Whether a sheet is open, which nothing scrolls behind, also with something above it. Beside menus and
    /// popovers what is under the pointer scrolls.
    fn holds_scrolls(&self) -> bool {
        self.0
            .entries
            .borrow()
            .iter()
            .any(|entry| entry.holds_scrolls)
    }

    /// Whether the press on content that is hit by `path` is on what a container shows, for a
    /// panel as new as `from` or newer: it is the container's, and not outside.
    fn hosted_in(&self, from: u64, path: &[ElementId]) -> bool {
        self.0.entries.borrow().iter().any(|entry| {
            entry.is_hosted()
                && entry.token >= from
                && entry.interactive
                && path.contains(&entry.element)
        })
    }

    /// The layer of the window whose content is under `root`, as [`window_layer`] made it.
    pub fn of_window(tree: &TreeRef, root: ElementId) -> Option<Self> {
        tree.with_kind_mut(root, |element: &mut FloatingLayerElement| {
            element.layer.clone()
        })
    }

    /// The name that what is shown next in the layer gets. What has this name or a later one is in front of what is
    /// there now.
    pub fn next(&self) -> u64 {
        self.0.next_token.get()
    }

    /// The first sheet or alert that opened in the window since `since` ([`next`](Self::next) of then) and is still
    /// drawn. It says that it is leaving only if none of the others is open either.
    pub fn sheet_since(&self, since: u64) -> Option<SheetInFront> {
        let entries = self.0.entries.borrow();
        let exiting = self.0.exiting.borrow();
        let open = entries
            .iter()
            .filter(|entry| entry.full_window() && entry.token >= since)
            .map(|entry| entry.token)
            .min();
        let leaving = exiting
            .iter()
            .filter(|(_, meta)| meta.full_window && meta.token >= since)
            .map(|(_, meta)| meta.token)
            .min();

        Some(SheetInFront {
            sheet: open.into_iter().chain(leaving).min()?,
            leaving: open.is_none(),
        })
    }

    /// Draws `inlays` from the next frame on, in place of those before.
    pub fn set_inlays(&self, inlays: Vec<Inlay>) {
        if *self.0.inlays.borrow() == inlays {
            return;
        }

        *self.0.inlays.borrow_mut() = inlays;

        if let (Some(tree), Some(id)) = (self.0.tree.upgrade(), self.0.id.get()) {
            tree.invalidate_paint(id);
        }
    }

    /// Draws the inlays that are under the sheet `under`, or those in front of everything that is there.
    fn paint_inlays(&self, under: Option<u64>, there: &[u64], list: &mut DisplayList) {
        for inlay in self.0.inlays.borrow().iter() {
            // One whose sheet has gone is in front, as it is in the window of its own that it goes back to.
            let sheet = inlay.under.filter(|sheet| there.contains(sheet));

            if sheet == under {
                list.commands.extend_from_slice(&inlay.commands);
            }
        }
    }

    /// What is shown, oldest first: the element and whether the pointer reaches it.
    fn shown(&self) -> Vec<(ElementId, bool)> {
        self.0
            .entries
            .borrow()
            .iter()
            .filter(|entry| !entry.is_hosted())
            .map(|entry| (entry.element, entry.interactive))
            .collect()
    }
}

/// Closes what is shown in the layer when the user presses outside it or presses Escape.
struct LayerHandler {
    layer: FloatingLayer,
}

impl EventHandler for LayerHandler {
    fn pointer(&mut self, event: &PointerEvent, _frame: Rect) -> EventResult {
        if event.kind != PointerKind::Down {
            return EventResult::NONE;
        }

        let Some(index) = self.layer.top(false) else {
            return EventResult::NONE;
        };

        // A press on a panel, or on a newer one, that nothing in it took is not outside it.
        if self.layer.on_panel(index, event.location) {
            return EventResult::consumed();
        }

        // A press outside the menus closes all of them, not the one that is deepest.
        if self.layer.is_menu(index) {
            self.layer.close_menus_from(0);
        } else {
            self.layer.dismiss(index);
        }

        EventResult {
            consumed: true,
            redraw: true,
            cancellable: false,
        }
    }

    fn key(&mut self, event: &KeyEvent) -> EventResult {
        if event.kind != KeyKind::Down {
            return EventResult::NONE;
        }

        // The arrows go through what the deepest menu has, and Left leaves a submenu.
        if matches!(event.key, Key::Up | Key::Down | Key::Home | Key::End)
            && self.layer.navigate_menu(event.key)
        {
            return EventResult {
                consumed: true,
                redraw: true,
                cancellable: false,
            };
        }

        if event.key == Key::Left
            && let Some((token, _, level)) = self.layer.top_menu()
            && level > 0
        {
            self.layer.dismiss(token);

            return EventResult {
                consumed: true,
                redraw: true,
                cancellable: false,
            };
        }

        // What is left is the menu's too: the dispatcher sees to that once the app has seen the key.
        if event.key != Key::Escape {
            return EventResult::NONE;
        }

        let Some(index) = self.layer.top(true) else {
            return EventResult::NONE;
        };

        self.layer.dismiss(index);

        EventResult {
            consumed: true,
            redraw: true,
            cancellable: false,
        }
    }
}

/// Holds the content of the window, and what is shown above it.
struct FloatingLayerElement {
    layer: FloatingLayer,
    binding: Option<EventBinding>,
    /// The non-floating content child (index 0); tracked explicitly so open/exiting panels never interfere.
    content: Cell<Option<ElementId>>,
}

impl FloatingLayerElement {
    fn content(layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }
}

impl FloatingLayerElement {
    /// Puts what is shown where its anchor is now. The anchors are where they are drawn, which a
    /// scrolling view moves without a layout, so this also runs when the layer is painted and hit.
    ///
    /// Outside a layout (`in_layout` false: a hit test between frames), a panel whose content changed is left where it
    /// is: placing it would lay out what changed in it there and then, without the animation that the change was made
    /// in, which the layout of the next frame applies. What moves in the panel would jump to its end, as a toggle in a
    /// popover did when the pointer moved after the press that flipped it, before the frame.
    fn follow_anchors(
        &self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        in_layout: bool,
    ) {
        struct PanelFollow {
            element: ElementId,
            anchor: ElementId,
            placement: FloatingPlacement,
            opened_at: Option<OpenedAt>,
            full_window: bool,
            free_position: Option<Rc<Cell<Point>>>,
        }

        // The anchors are where they are drawn, and what is shown here is drawn moved by what moves
        // this layer, so it is put that much back.
        let moved = layout.drawn_shift(id);
        let panels: Vec<PanelFollow> = self
            .layer
            .0
            .entries
            .borrow()
            .iter()
            .filter_map(|entry| {
                let panel = entry.own()?;

                Some(PanelFollow {
                    element: entry.element,
                    anchor: panel.anchor,
                    placement: panel.placement,
                    opened_at: panel.opened_at.clone(),
                    full_window: panel.full_window,
                    free_position: panel.free_position.clone(),
                })
            })
            .collect();

        for PanelFollow {
            element,
            anchor,
            placement,
            opened_at,
            full_window,
            free_position,
        } in panels
        {
            if let Some(position) = free_position {
                if !in_layout {
                    continue;
                }

                let mut size = layout.size_that_fits(element, ProposedSize::default());

                if size.width > bounds.width || size.height > bounds.height {
                    size = layout.size_that_fits(
                        element,
                        ProposedSize {
                            width: Some(size.width.min(bounds.width)),
                            height: Some(size.height.min(bounds.height)),
                        },
                    );
                }

                let origin = position.get();
                let at = Point::new(origin.x - moved.x, origin.y - moved.y);

                layout.place(
                    element,
                    at,
                    ProposedSize {
                        width: Some(size.width),
                        height: Some(size.height),
                    },
                );
                continue;
            }

            if !layout.contains(anchor) || (!in_layout && layout.needs_arrange(element)) {
                continue;
            }

            if full_window {
                layout.place(
                    element,
                    Point::new(bounds.x, bounds.y),
                    ProposedSize {
                        width: Some(bounds.width),
                        height: Some(bounds.height),
                    },
                );
                continue;
            }

            // Its own size, up to the layer's.
            let mut size = layout.size_that_fits(element, ProposedSize::default());

            if size.width > bounds.width || size.height > bounds.height {
                size = layout.size_that_fits(
                    element,
                    ProposedSize {
                        width: Some(size.width.min(bounds.width)),
                        height: Some(size.height.min(bounds.height)),
                    },
                );
            }

            let shift = layout.drawn_shift(anchor);
            let frame = layout
                .frame_of(anchor)
                .translated(shift.x - moved.x, shift.y - moved.y);
            let anchor = match opened_at {
                Some(at) => {
                    let at = at.place(Point::new(frame.x, frame.y), layout.content_offset(anchor));

                    Rect::new(at.x, at.y, 0.0, 0.0)
                }
                None => frame,
            };
            let origin = self
                .layer
                .on_its_side(element, |side| side.place(size, anchor, &placement, bounds));

            layout.place(
                element,
                origin,
                ProposedSize {
                    width: Some(size.width),
                    height: Some(size.height),
                },
            );
        }
    }
}

impl ElementKind for FloatingLayerElement {
    fn name(&self) -> &'static str {
        "FloatingLayer"
    }

    fn event_binding(&self) -> Option<EventBinding> {
        self.binding.clone()
    }

    fn is_about_the_first(&self) -> bool {
        true
    }

    fn exiting_children(&self) -> Vec<ElementId> {
        self.layer.0.exiting.ids()
    }

    fn drag_region_role(&self) -> crate::tree::DragRegionRole {
        if !self.layer.0.container && self.layer.top(false).is_some() {
            crate::tree::DragRegionRole::Block
        } else {
            crate::tree::DragRegionRole::Pass
        }
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        Self::content(layout, id).map_or(Size::default(), |content| {
            layout.size_that_fits(content, proposal)
        })
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        if let Some(content) = Self::content(layout, id) {
            layout.place(content, Point::new(bounds.x, bounds.y), proposal);
        }

        self.follow_anchors(layout, id, bounds, true);
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let bounds = layout.frame_of(id);

        // A frame is painted after its layout.
        self.follow_anchors(layout, id, bounds, true);

        let begin = list.mark();

        if let Some(content) = Self::content(layout, id) {
            layout.paint(content, list);
        }

        let shown: Vec<(ElementId, u64)> = self
            .layer
            .0
            .entries
            .borrow()
            .iter()
            .filter(|entry| !entry.is_hosted())
            .map(|entry| (entry.element, entry.token))
            .collect();
        let leaving: Vec<(ElementId, LeavingMeta)> = self.layer.0.exiting.borrow().clone();

        if leaving
            .iter()
            .any(|(element, _)| layout.exit_finished(*element))
        {
            layout.request_sync(id);

            list.animating = true;
        }

        // What is leaving is drawn where it was, behind what is shown, and goes when it is over.
        let elements: Vec<(ElementId, u64)> = leaving
            .into_iter()
            .map(|(element, meta)| (element, meta.token))
            .chain(shown)
            .collect();

        // What floats is in front of the ring of a view that is behind it.
        if !self.layer.0.container || !elements.is_empty() {
            list.draw_rings_since(begin);
        }

        // What a container shows is cut to it.
        if self.layer.0.container && !elements.is_empty() {
            let mut inside = list.scratch();

            for (element, _) in elements {
                layout.paint(element, &mut inside);
                inside.draw_rings();
            }

            list.absorb(&inside);
            list.commands.push(elg_render::display::Command::Clip(
                elg_render::display::Clip {
                    rect: bounds,
                    radii: elg_geometry::CornerRadii::default(),
                    children: inside.commands,
                },
            ));

            return;
        }

        let there: Vec<u64> = elements.iter().map(|(_, token)| *token).collect();

        for (element, token) in elements {
            self.layer.paint_inlays(Some(token), &there, list);
            layout.paint(element, list);
            list.draw_rings_since(begin);
        }

        self.layer.paint_inlays(None, &there, list);
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        let bounds = layout.frame_of(id);

        self.follow_anchors(layout, id, bounds, false);

        // The newest is in front.
        for (element, interactive) in self.layer.shown().into_iter().rev() {
            if interactive && layout.hit_test(element, point, path) {
                return true;
            }
        }

        // While something closes on a press outside, the press is the layer's, unless it is on
        // what a container shows for it or something newer. A scroll closes nothing.
        if !self.layer.0.container
            && let Some(modal) = self.layer.top(false)
            && (!layout.hit_scrolls() || self.layer.holds_scrolls())
        {
            let depth = path.len();

            if let Some(content) = Self::content(layout, id)
                && layout.hit_test(content, point, path)
                && self.layer.hosted_in(modal, path)
            {
                return true;
            }

            path.truncate(depth);

            return true;
        }

        Self::content(layout, id).is_some_and(|content| layout.hit_test(content, point, path))
    }
}

impl FloatingLayer {
    /// What finished leaving is removed after a layout, outside it.
    fn finish_exits_after_layout(&self, tree: &TreeRef, id: ElementId) {
        self.0.exiting.register_sync(tree, id);
    }
}

/// A view in a layer for what is shown above it.
struct WindowLayer {
    content: View,
}

impl ViewNode for WindowLayer {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let layer = FloatingLayer::new(context.tree(), false);
        let binding = Some(EventBinding {
            handler: handler_ref(LayerHandler {
                layer: layer.clone(),
            }),
            enabled: true,
            filtered: false,
            environment: context.environment().clone(),
        });
        let id = context.tree().insert(FloatingLayerElement {
            layer: layer.clone(),
            binding,
            content: Cell::new(None),
        });

        layer.0.id.set(Some(id));
        layer.finish_exits_after_layout(context.tree(), id);
        layer.follow_focus(context.environment().get::<FocusKey>());

        crate::view::update::watch_owned_children(context, id);

        let mut environment = context.environment().clone();

        environment.set::<FloatingLayerKey>(Some(layer));

        let content = self
            .content
            .lower_owned(&context.with_environment(environment));

        context.tree().attach(id, content);
        context
            .tree()
            .with_kind_mut(id, |element: &mut FloatingLayerElement| {
                element.content.set(Some(content));
            });

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<WindowLayer>())
        else {
            return false;
        };

        let Some((layer, content_id)) = context
            .tree()
            .with_kind_mut(id, |element: &mut FloatingLayerElement| {
                if let Some(binding) = &mut element.binding {
                    binding.environment = context.environment().clone();
                }

                element
                    .content
                    .get()
                    .map(|content_id| (element.layer.clone(), content_id))
            })
            .flatten()
        else {
            return false;
        };

        layer.follow_focus(untrack(|| context.environment().get::<FocusKey>()));

        let mut environment = context.environment().clone();

        environment.set::<FloatingLayerKey>(Some(layer));

        let child_ctx = context.with_environment(environment);

        self.content
            .update_child(&old.content, id, content_id, &child_ctx);

        if let Some(next_content) = context.tree().children(id).first().copied() {
            context
                .tree()
                .with_kind_mut(id, |element: &mut FloatingLayerElement| {
                    element.content.set(Some(next_content));
                });
        }

        true
    }
}

/// `content` with a layer over it, where the views inside show what floats. A window has one.
pub fn window_layer(content: impl IntoView) -> View {
    View::new(WindowLayer {
        content: content.into_view(),
    })
}

/// The layer of the container that the views below are in, if there is one: what is shown there
/// is above what the container holds, under what is outside it, and kept within and cut to it.
pub struct ContainerLayerKey;

impl EnvironmentKey for ContainerLayerKey {
    type Value = Option<FloatingLayer>;

    const NAME: &'static str = "elg.container_layer";

    fn default_value(_: &EnvironmentValues) -> Option<FloatingLayer> {
        None
    }
}

/// A view in a layer of its own.
struct ContainerLayer {
    content: View,
}

impl ViewNode for ContainerLayer {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let layer = FloatingLayer::new(context.tree(), true);
        let id = context.tree().insert(FloatingLayerElement {
            layer: layer.clone(),
            binding: None,
            content: Cell::new(None),
        });

        layer.0.id.set(Some(id));
        layer.finish_exits_after_layout(context.tree(), id);
        *layer.0.window.borrow_mut() = untrack(|| context.environment().get::<FloatingLayerKey>());

        crate::view::update::watch_owned_children(context, id);

        let mut environment = context.environment().clone();

        environment.set::<ContainerLayerKey>(Some(layer));

        let content = self
            .content
            .lower_owned(&context.with_environment(environment));

        context.tree().attach(id, content);
        context
            .tree()
            .with_kind_mut(id, |element: &mut FloatingLayerElement| {
                element.content.set(Some(content));
            });

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<ContainerLayer>())
        else {
            return false;
        };

        let Some((layer, content_id)) = context
            .tree()
            .with_kind_mut(id, |element: &mut FloatingLayerElement| {
                element
                    .content
                    .get()
                    .map(|content_id| (element.layer.clone(), content_id))
            })
            .flatten()
        else {
            return false;
        };

        let next_window = untrack(|| context.environment().get::<FloatingLayerKey>());
        let same_window = match (layer.0.window.borrow().as_ref(), next_window.as_ref()) {
            (Some(a), Some(b)) => Rc::ptr_eq(&a.0, &b.0),
            (None, None) => true,
            _ => false,
        };

        if !same_window {
            if !layer.0.entries.borrow().is_empty() {
                return false;
            }
            *layer.0.window.borrow_mut() = next_window;
        }

        let mut environment = context.environment().clone();

        environment.set::<ContainerLayerKey>(Some(layer));

        let child_ctx = context.with_environment(environment);

        self.content
            .update_child(&old.content, id, content_id, &child_ctx);

        if let Some(next_content) = context.tree().children(id).first().copied() {
            context
                .tree()
                .with_kind_mut(id, |element: &mut FloatingLayerElement| {
                    element.content.set(Some(next_content));
                });
        }

        true
    }
}

/// Marks a view as a container for what floats with the boundary `Container`.
#[crate::dot_helpers]
pub trait FloatingContainerExt: IntoView + Sized {
    /// What floats inside this view with the boundary `Container` is above what this view holds and
    /// under the views outside it, kept within it and cut to it, and moves with it when it scrolls
    /// or moves. Escape and a press outside still close it, as in the window.
    fn floating_container(self) -> View {
        View::new(ContainerLayer {
            content: self.into_view(),
        })
    }
}

impl<V: IntoView> FloatingContainerExt for V {}

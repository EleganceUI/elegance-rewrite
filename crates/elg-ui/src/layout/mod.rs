//! Sizing and placing elements.

pub(crate) mod container;
pub(crate) mod layout_value;
pub(crate) mod modifiers;
pub(crate) mod size_observer;

use crate::graphics::paint::DisplayList;
use crate::tree::{ElementId, Tree};
use elg_animation::{Animated, Animation, ImplicitAnimation, layout_animation};
use elg_geometry::{
    Alignment, Axis, LayoutDirection, Point, ProposedSize, Rect, Size, VerticalAlignment,
};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;

/// The space between the children of a stack, and between grid tracks, when none is given.
pub const DEFAULT_STACK_SPACING: f32 = 8.0;

/// How many sizes an element keeps. Few proposals reach one element in a layout: a stack probes
/// the smallest, the largest and the final size.
const SIZE_CACHE_LIMIT: usize = 16;

/// Where a view of `size` goes in `container` so that it is aligned there (left-to-right).
pub fn aligned_position(container: Rect, size: Size, alignment: Alignment) -> Point {
    aligned_position_in(container, size, alignment, LayoutDirection::LeftToRight)
}

/// Where a view of `size` goes in `container` so that it is aligned there for `direction`.
pub fn aligned_position_in(
    container: Rect,
    size: Size,
    alignment: Alignment,
    direction: LayoutDirection,
) -> Point {
    let horizontal = alignment.horizontal.fraction_in(direction);
    let vertical = match alignment.vertical {
        VerticalAlignment::Top => 0.0,
        VerticalAlignment::Center => 0.5,
        VerticalAlignment::Bottom
        | VerticalAlignment::FirstTextBaseline
        | VerticalAlignment::LastTextBaseline => 1.0,
    };

    Point::new(
        container.x + (container.width - size.width) * horizontal,
        container.y + (container.height - size.height) * vertical,
    )
}

/// The sizes an element said for the proposals it was asked about, a few of them: when it is full the one asked
/// about longest ago goes. What an answer is does not depend on which are kept, only how often it is made.
#[derive(Default)]
pub(crate) struct SizeCache {
    /// Each answer, with when it was last asked about by `clock`.
    entries: Vec<(ProposedSize, Size, u64)>,
    clock: u64,
}

impl SizeCache {
    /// What was said for `proposal`, if it is kept; it is the one asked about last.
    fn get(&mut self, proposal: ProposedSize) -> Option<Size> {
        if proposal.width.is_some_and(f32::is_nan) || proposal.height.is_some_and(f32::is_nan) {
            return None;
        }

        let entry = self
            .entries
            .iter_mut()
            .find(|(asked, ..)| *asked == proposal)?;

        self.clock += 1;
        entry.2 = self.clock;

        Some(entry.1)
    }

    /// Keeps `size` for `proposal`, in the place of the one asked about longest ago when the cache is full.
    fn insert(&mut self, proposal: ProposedSize, size: Size) {
        if proposal.width.is_some_and(f32::is_nan) || proposal.height.is_some_and(f32::is_nan) {
            return;
        }

        self.clock += 1;

        let entry = (proposal, size, self.clock);

        if self.entries.len() < SIZE_CACHE_LIMIT {
            self.entries.push(entry);

            return;
        }

        if let Some(oldest) = self.entries.iter_mut().min_by_key(|(.., used)| *used) {
            *oldest = entry;
        }
    }

    /// Forgets every size: what they were measured with has changed.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// What an element keeps of its layout.
pub(crate) struct LayoutState {
    /// The sizes asked for, by proposal.
    pub size_cache: SizeCache,
    /// Whether it was ever placed.
    pub placed: bool,
    /// It or something inside it changed since it was last arranged.
    pub needs_arrange: bool,
    pub last_proposal: Option<ProposedSize>,
    /// Where the element was last placed to be: what its children were arranged inside.
    pub frame: Rect,
    /// Where it is drawn now: on its way to `frame` when the layout that moved it was animated.
    pub shown: Animated<Rect>,
    /// Whether its layout glides when animated: `None` as what it is inside does.
    pub animates: Option<bool>,
    /// Horizontal layout direction override for this element and its subtree, if set.
    pub layout_direction: Option<LayoutDirection>,
    /// Reduced-motion override for this element and its subtree, if set.
    pub reduced_motion: Option<bool>,
    /// The next place it moves to is not glided to.
    pub snap_next: bool,
    /// The `animation` modifiers around it, the nearest first: what it animates its changes of
    /// place with, in the update where the value one watches changed.
    pub implicit: Vec<Rc<ImplicitAnimation>>,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            size_cache: SizeCache::default(),
            placed: false,
            needs_arrange: true,
            last_proposal: None,
            frame: Rect::default(),
            shown: Animated::new(Rect::default()),
            animates: None,
            layout_direction: None,
            reduced_motion: None,
            snap_next: false,
            implicit: Vec::new(),
        }
    }
}

/// One layout pass over a tree. It holds the tree for as long as it lives: what an element asks of
/// its children goes through it, and nothing else reaches the tree meanwhile.
pub struct Layout<'a> {
    tree: &'a mut Tree,
    /// Whether the hit test that is going on looks for what a scroll or a pinch goes to, and not for what
    /// is pressed.
    hit_scrolls: bool,
    /// Resolved horizontal layout direction of the element currently being measured or arranged.
    direction: LayoutDirection,
}

impl<'a> Layout<'a> {
    pub(crate) fn new(tree: &'a mut Tree) -> Self {
        Self {
            tree,
            hit_scrolls: false,
            direction: LayoutDirection::LeftToRight,
        }
    }

    fn with_direction(tree: &'a mut Tree, direction: LayoutDirection) -> Self {
        Self {
            tree,
            hit_scrolls: false,
            direction,
        }
    }

    /// A pass whose hit tests look for what a scroll or a pinch goes to.
    pub(crate) fn for_scrolls(tree: &'a mut Tree) -> Self {
        Self {
            tree,
            hit_scrolls: true,
            direction: LayoutDirection::LeftToRight,
        }
    }

    /// Horizontal layout direction of the element currently being laid out.
    pub fn layout_direction(&self) -> LayoutDirection {
        self.direction
    }

    /// Whether reduced motion is active for `id`.
    pub(crate) fn is_reduced_motion(&self, id: ElementId) -> bool {
        self.tree.is_reduced_motion(id)
    }

    /// Asks for `id` to be synced when the layout is over: it has children to make or end.
    pub fn request_sync(&mut self, id: ElementId) {
        self.tree.pending_syncs.push(id);
    }

    /// Has `id`, and what it is inside, laid out again: what it was laid out by has changed, though what
    /// it was proposed and its own size have not. Done for an element that is not placed yet in this pass,
    /// it is placed in it.
    pub(crate) fn invalidate_layout(&mut self, id: ElementId) {
        self.tree.invalidate_layout(id);
    }

    /// Where the item `key` of a list inside the element is along the list, if one has it.
    pub fn item_offset(
        &mut self,
        id: ElementId,
        key: &crate::view::foreach::ItemKey,
    ) -> Option<(Axis, f32)> {
        self.tree
            .with_taken(id, |_, kind| kind.item_offset(key))
            .flatten()
    }

    /// What the element said to its layout for the key `name`, if its value is a `V`.
    pub(crate) fn layout_value<V: Clone + 'static>(&self, id: ElementId, name: &str) -> Option<V> {
        let content = self.tree.get(id)?;
        let kind = std::any::TypeId::of::<V>();
        let (_, _, value) = content
            .layout_values
            .iter()
            .find(|(key, found, _)| key == name && *found == kind)?;

        value.downcast_ref::<V>().cloned()
    }

    /// The children of an element, in order.
    pub fn children(&self, id: ElementId) -> Vec<ElementId> {
        self.tree
            .get(id)
            .map(|content| content.children.clone())
            .unwrap_or_default()
    }

    /// The children of an element as a layout around them sees them: those it shows now, with
    /// what is flattened (an empty view, which takes no place) replaced by what is inside it.
    pub fn layout_children(&self, id: ElementId) -> Vec<ElementId> {
        self.children_seen(id, false)
    }

    /// The same, with what is on its way out, which is drawn and takes no place.
    pub(crate) fn children_seen(&self, id: ElementId, with_leaving: bool) -> Vec<ElementId> {
        let mut found = Vec::new();

        for child in self.children(id) {
            let hidden = self
                .tree
                .get(child)
                .and_then(|content| content.kind.as_ref())
                .is_some_and(|kind| kind.is_hidden());

            if hidden {
                continue;
            }

            let flattened = self
                .tree
                .get(child)
                .and_then(|content| content.kind.as_ref())
                .is_some_and(|kind| kind.flattened_by_layouts());

            if flattened {
                let leaving = self
                    .tree
                    .get(child)
                    .and_then(|content| content.kind.as_ref())
                    .map(|kind| kind.exiting_children())
                    .unwrap_or_default();

                // What is leaving is behind what came.
                if with_leaving {
                    found.extend(leaving.iter().copied());
                }

                found.extend(
                    self.children_seen(child, with_leaving)
                        .into_iter()
                        .filter(|id| !leaving.contains(id)),
                );
            } else {
                found.push(child);
            }
        }

        found
    }

    /// Where the element is drawn now; empty for one that was never placed. While a layout that
    /// moved it is animated, that is on the way to [`target_of`](Self::target_of).
    pub fn frame_of(&self, id: ElementId) -> Rect {
        self.tree
            .get(id)
            .map(|content| content.layout.shown.current())
            .unwrap_or_default()
    }

    /// Where the element was last placed to be, whatever it is drawn at now.
    pub fn target_of(&self, id: ElementId) -> Rect {
        self.tree
            .get(id)
            .map(|content| content.layout.frame)
            .unwrap_or_default()
    }

    /// Whether the element is still on its way to where it was placed.
    pub fn is_moving(&self, id: ElementId) -> bool {
        self.tree
            .get(id)
            .is_some_and(|content| content.layout.shown.animating())
    }

    /// What the element is inside.
    pub fn parent_of(&self, id: ElementId) -> Option<ElementId> {
        self.tree.get(id).and_then(|content| content.parent)
    }

    /// Whether the element is a transition that was removed and has finished leaving.
    pub fn exit_finished(&self, id: ElementId) -> bool {
        self.tree
            .get(id)
            .and_then(|content| content.kind.as_ref())
            .and_then(|kind| kind.exit_finished())
            .unwrap_or(false)
    }

    /// Whether the element is still in the tree.
    pub fn contains(&self, id: ElementId) -> bool {
        self.tree.get(id).is_some()
    }

    /// Whether something in the element changed since it was last laid out, and the next layout is to lay it out again.
    pub fn needs_arrange(&self, id: ElementId) -> bool {
        self.tree
            .get(id)
            .is_some_and(|content| content.layout.needs_arrange)
    }

    /// How far what is drawn inside the element is from where it was laid out: the offsets of the
    /// elements above it, as [`TreeRef::drawn_shift`](crate::tree::TreeRef::drawn_shift) gives them.
    pub fn drawn_shift(&self, id: ElementId) -> Point {
        let mut shift = Point::default();
        let mut above = self.tree.get(id).and_then(|content| content.parent);

        while let Some(parent) = above {
            let Some(content) = self.tree.get(parent) else {
                break;
            };

            if let Some(kind) = &content.kind {
                let offset = kind.content_offset();

                shift = Point::new(shift.x + offset.x, shift.y + offset.y);
            }

            above = content.parent;
        }

        shift
    }

    /// How far what is inside the element is drawn from where it was laid out, by the element alone.
    pub(crate) fn content_offset(&self, id: ElementId) -> Point {
        self.tree.content_offset(id)
    }

    /// Whether the hit test that is going on looks for what a scroll or a pinch goes to.
    pub(crate) fn hit_scrolls(&self) -> bool {
        self.hit_scrolls
    }

    /// Whether `point` hits the element or something inside it; `path` gains what it hits.
    pub fn hit_test(&mut self, id: ElementId, point: Point, path: &mut Vec<ElementId>) -> bool {
        path.push(id);

        let hit_scrolls = self.hit_scrolls;
        let direction = self.tree.layout_direction(id);
        let hit = self
            .tree
            .with_taken(id, |tree, kind| {
                kind.hit(
                    &mut Layout {
                        tree,
                        hit_scrolls,
                        direction,
                    },
                    id,
                    point,
                    path,
                )
            })
            .unwrap_or(false);

        if !hit {
            path.pop();
        }

        hit
    }

    /// Adds what the element draws to `list`.
    pub fn paint(&mut self, id: ElementId, list: &mut DisplayList) {
        self.tree.with_taken(id, |tree, kind| {
            kind.paint(&mut Layout::new(tree), id, list);
        });

        // A frame is made while it moves, until it is where it was placed.
        if self.is_moving(id) {
            list.animating = true;
        }
    }

    /// Paints what is on its way out of the lists inside the element, which a layout that paints
    /// its own children does not otherwise reach, and asks for what is over to be removed.
    pub fn paint_exiting(&mut self, id: ElementId, list: &mut DisplayList) {
        let shown = self.children_seen(id, false);

        for child in self.children_seen(id, true) {
            if shown.contains(&child) {
                continue;
            }

            self.paint(child, list);

            if self.exit_finished(child) {
                if let Some(owner) = self.parent_of(child) {
                    self.request_sync(owner);
                }

                list.animating = true;
            }
        }
    }

    /// The children of the element as a layout around them sees them, back to front: by z-index,
    /// and in the order they are in where that is the same.
    pub fn paint_order(&mut self, id: ElementId) -> Vec<ElementId> {
        let mut order: Vec<(f32, ElementId)> = self
            .children_seen(id, true)
            .into_iter()
            .map(|child| (self.z_index(child), child))
            .collect();

        order.sort_by(|a, b| a.0.total_cmp(&b.0));

        order.into_iter().map(|(_, child)| child).collect()
    }

    /// Where the element is in front of or behind the others of its parent.
    pub fn z_index(&mut self, id: ElementId) -> f32 {
        let z = self
            .tree
            .with_taken(id, |tree, kind| kind.z_index(&mut Layout::new(tree), id))
            .unwrap_or(0.0);

        if z.is_nan() { 0.0 } else { z }
    }

    /// How much room a stack gives the element before others: higher first.
    pub fn layout_priority(&mut self, id: ElementId) -> f32 {
        let priority = self
            .tree
            .with_taken(id, |tree, kind| {
                kind.layout_priority(&mut Layout::new(tree), id)
            })
            .unwrap_or(0.0);

        // A priority that is not a number is none, as stacks sort and group by it.
        if priority.is_nan() { 0.0 } else { priority }
    }

    /// The size that the view in `id`'s place keeps as a pane of a split view; see
    /// [`ElementKind::pane_size`](crate::tree::ElementKind::pane_size).
    pub fn pane_size(&mut self, id: ElementId) -> Option<elg_reactive::Binding<Option<f32>>> {
        self.tree
            .with_taken(id, |tree, kind| kind.pane_size(&mut Layout::new(tree), id))
            .flatten()
    }

    /// What a grid reads of the view in `id`'s place; see [`ElementKind::grid_cell`](crate::tree::ElementKind::grid_cell).
    pub fn grid_cell(&mut self, id: ElementId) -> crate::stacks::grid_view::GridCell {
        self.tree
            .with_taken(id, |tree, kind| kind.grid_cell(&mut Layout::new(tree), id))
            .unwrap_or_default()
    }

    /// Whether the element is flexible space.
    pub fn is_spacer(&mut self, id: ElementId) -> bool {
        self.tree
            .with_taken(id, |tree, kind| kind.is_spacer(&mut Layout::new(tree), id))
            .unwrap_or(false)
    }

    /// Distance from `id`'s top edge to its first (`last == false`) or last (`last == true`) text
    /// baseline when laid out with `proposal`, or `None` when it has no text baseline.
    pub fn text_baseline(
        &mut self,
        id: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let direction = self.tree.layout_direction(id);
        self.tree
            .with_taken(id, |tree, kind| {
                kind.text_baseline(
                    &mut Layout::with_direction(tree, direction),
                    id,
                    proposal,
                    last,
                )
            })
            .flatten()
            .filter(|y| y.is_finite())
    }

    /// Reads properties of `id`'s element kind without modifying the tree.
    pub(crate) fn with_kind<R>(
        &self,
        id: ElementId,
        f: impl FnOnce(&dyn crate::tree::ElementKind) -> R,
    ) -> Option<R> {
        let kind = self.tree.get(id)?.kind.as_deref()?;

        Some(f(kind))
    }

    /// The size the element takes for `proposal`: what it said before for the same proposal, or
    /// else what it measures now. An element that is gone takes none.
    pub fn size_that_fits(&mut self, id: ElementId, proposal: ProposedSize) -> Size {
        let Some(content) = self.tree.get_mut(id) else {
            return Size::default();
        };

        if let Some(size) = content.layout.size_cache.get(proposal) {
            return size;
        }

        // An element whose behaviour is out, as it is being measured, has no answer to keep.
        let direction = self.tree.layout_direction(id);
        let Some(size) = self.tree.with_taken(id, |tree, kind| {
            kind.measure(&mut Layout::with_direction(tree, direction), id, proposal)
        }) else {
            return Size::default();
        };

        if let Some(content) = self.tree.get_mut(id) {
            content.layout.size_cache.insert(proposal, size);
        }

        size
    }

    /// Sizes the element for `proposal`, puts it at `position` and places what is inside it. An
    /// element that was placed there with that proposal, and that nothing inside changed since, is
    /// left as it is.
    pub fn place(&mut self, id: ElementId, position: Point, proposal: ProposedSize) {
        let size = self.size_that_fits(id, proposal);
        let target = Rect::new(position.x, position.y, size.width, size.height);

        let Some(content) = self.tree.get_mut(id) else {
            return;
        };

        // An element whose behaviour is out cannot be arranged now: it is not marked as placed.
        if content.kind.is_none() {
            return;
        }

        let state = &mut content.layout;

        if state.placed
            && !state.needs_arrange
            && state.frame == target
            && state.last_proposal == Some(proposal)
        {
            return;
        }

        self.move_to(id, target);

        let Some(state) = self.tree.get_mut(id).map(|content| &mut content.layout) else {
            return;
        };

        state.placed = true;
        state.frame = target;
        state.last_proposal = Some(proposal);
        state.needs_arrange = false;
        self.tree.bump_layout_revision();

        let direction = self.tree.layout_direction(id);
        let arranged = catch_unwind(AssertUnwindSafe(|| {
            self.tree.with_taken(id, |tree, kind| {
                kind.arrange(
                    &mut Layout::with_direction(tree, direction),
                    id,
                    target,
                    proposal,
                );
            });
        }));

        // An arrangement that did not finish is not taken for one that did.
        if let Err(payload) = arranged {
            if let Some(content) = self.tree.get_mut(id) {
                content.layout.needs_arrange = true;
            }

            resume_unwind(payload);
        }
    }

    /// Has the element drawn where `target` is: at once, or on the way there when the layout is
    /// animated, the element was placed before, and it is not one that does not glide.
    fn move_to(&mut self, id: ElementId, target: Rect) {
        let Some(state) = self.tree.get_mut(id).map(|content| &mut content.layout) else {
            return;
        };
        let snap = std::mem::take(&mut state.snap_next);

        if state.placed && state.frame == target {
            return;
        }

        let (placed, before, from) = (state.placed, state.frame, state.shown.current());
        let animated = placed && !snap && finite(target) && finite(from);
        let reduced = self.tree.is_reduced_motion(id);
        let animation = layout_animation()
            .or_else(|| self.tree.implicit_animation(id))
            .filter(|_| animated)
            .filter(|_| self.tree.animates_layout(id))
            .filter(|anim| !reduced || !anim.respects_reduced_motion());

        if let Some(state) = self.tree.get_mut(id).map(|content| &mut content.layout) {
            state.shown.set(target, animation.as_deref());
        }

        // What is leaving inside it goes along when it only moves, and is not laid out to do so.
        let moved_by = (target.x - before.x, target.y - before.y);
        let only_moved = target.width == before.width && target.height == before.height;

        if placed && only_moved && finite(target) && finite(before) {
            for leaving in self.leaving_inside(id) {
                self.move_along(leaving, moved_by, animation.as_deref());
            }
        }
    }

    /// The elements on their way out of the lists that are directly inside the element.
    fn leaving_inside(&self, id: ElementId) -> Vec<ElementId> {
        let mut found = Vec::new();
        let mut pending = self.children(id);

        while let Some(child) = pending.pop() {
            let Some(kind) = self
                .tree
                .get(child)
                .and_then(|content| content.kind.as_ref())
                .filter(|kind| kind.flattened_by_layouts())
            else {
                continue;
            };

            let exiting = kind.exiting_children();

            for &leaving in &exiting {
                if !found.contains(&leaving) {
                    found.push(leaving);
                }
            }

            pending.extend(
                self.children(child)
                    .into_iter()
                    .filter(|grand| !exiting.contains(grand)),
            );
        }

        found
    }

    /// Moves the element and what is inside it by `by`, as far as it was placed.
    fn move_along(&mut self, id: ElementId, by: (f32, f32), animation: Option<&Animation>) {
        if let Some(content) = self.tree.get_mut(id) {
            let state = &mut content.layout;

            if state.placed {
                let moved = state.frame.translated(by.0, by.1);

                state.frame = moved;
                state.shown.set(moved, animation);
            }
        }

        for child in self.children(id) {
            self.move_along(child, by, animation);
        }
    }
}

/// Whether every number of the rectangle is one a drawing can use.
fn finite(rect: Rect) -> bool {
    [rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|value| value.is_finite())
}

//! The elements of one window, kept in an arena.
//!
//! An element is named by an [`ElementId`], which says which use of its slot it is, so an id of an
//! element that has gone is never taken for the element that took its place.
//!
//! The tree is shared (`TreeRef`), and every call on it borrows it for its own duration only. No
//! app code runs inside such a borrow: props are read before the element is changed, and what
//! leaves the tree, such as the behaviour of a removed element, is dropped after the borrow ends.

pub(crate) mod frame;

use crate::events::target::{EventBinding, EventTarget};
use crate::graphics::paint::DisplayList;
use crate::layout::layout_value::LayoutKey;
use crate::layout::{Layout, LayoutState};
use elg_core::throw_usage;
use elg_geometry::{Point, ProposedSize, Size};
use elg_reactive::DeferEffects;
use std::any::Any;
use std::cell::{Ref, RefCell, RefMut};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::{Rc, Weak};

/// Names an element. It is stale once the element is removed, and stays stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ElementId {
    index: u32,
    generation: u32,
}

impl ElementId {
    /// A number that is the element's and no other that is, or was, in the tree.
    pub fn number(self) -> u64 {
        u64::from(self.generation) << 32 | u64::from(self.index)
    }

    /// Recovers an `ElementId` from its [`number`](Self::number).
    pub(crate) fn from_number(number: u64) -> Self {
        Self {
            index: number as u32,
            generation: (number >> 32) as u32,
        }
    }
}

/// How an element affects window drag regions in its drawn frame.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DragRegionRole {
    /// Transparent to drag regions unless enclosed by a non-drag handler (`BlockChildren`).
    Pass,
    /// Marks its drawn frame as a window drag area.
    Drag,
    /// Excludes its drawn frame from window drag areas.
    Block,
    /// Excludes hit-testable leaf descendants from window drag areas without blocking gaps.
    BlockChildren,
}

/// What an element is and does. Layout, painting and hit testing are methods of it in the slices
/// that bring them.
pub trait ElementKind: Any {
    fn name(&self) -> &'static str;

    /// The size the element takes for `proposal`. Asked through [`Layout::size_that_fits`], which
    /// remembers the answer until the layout of the element or of something inside it is
    /// invalidated.
    fn measure(
        &mut self,
        _layout: &mut Layout<'_>,
        _element: ElementId,
        _proposal: ProposedSize,
    ) -> Size {
        Size::default()
    }

    /// If this element transparently wraps a single child without altering its layout proposal or
    /// position, returns that child so propagated layout queries (`z_index`, `layout_priority`,
    /// `pane_size`, `grid_cell`, `is_spacer`, `text_baseline`) forward automatically.
    fn wrapped_child(&self, _layout: &Layout<'_>, _element: ElementId) -> Option<ElementId> {
        None
    }

    /// Distance from this element's top edge to its first (`last == false`) or last
    /// (`last == true`) text baseline when laid out with `proposal`, or `None` when it has none.
    fn text_baseline(
        &mut self,
        layout: &mut Layout<'_>,
        element: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let child = self.wrapped_child(layout, element)?;

        layout.text_baseline(child, proposal, last)
    }

    /// How much a stack gives this element room before others: higher first.
    fn layout_priority(&mut self, layout: &mut Layout<'_>, element: ElementId) -> f32 {
        self.wrapped_child(layout, element)
            .map_or(0.0, |child| layout.layout_priority(child))
    }

    /// The size that the view in this place keeps as a pane of a split view, where it was given one. An element that
    /// wraps a view says what the view does.
    fn pane_size(
        &mut self,
        layout: &mut Layout<'_>,
        element: ElementId,
    ) -> Option<elg_reactive::Binding<Option<f32>>> {
        self.wrapped_child(layout, element)
            .and_then(|child| layout.pane_size(child))
    }

    /// What a grid reads of the view in this place: how many columns it spans, how it is aligned in
    /// its cell, and which row it is of. An element that wraps a view says what the view does.
    fn grid_cell(
        &mut self,
        layout: &mut Layout<'_>,
        element: ElementId,
    ) -> crate::stacks::grid_view::GridCell {
        self.wrapped_child(layout, element)
            .map_or_else(Default::default, |child| layout.grid_cell(child))
    }

    /// Adds what the element draws, and what is inside it, to `list`.
    fn paint(&mut self, _layout: &mut Layout<'_>, _element: ElementId, _list: &mut DisplayList) {}

    /// Whether `point` hits this element or something inside it. On a hit `path` has gained the
    /// element and what is under the point, outermost first; on a miss it is as it was.
    fn hit(
        &mut self,
        _layout: &mut Layout<'_>,
        _element: ElementId,
        _point: Point,
        _path: &mut Vec<ElementId>,
    ) -> bool {
        false
    }

    /// Where the element is in front of or behind the others of its parent: higher is in front.
    fn z_index(&mut self, layout: &mut Layout<'_>, element: ElementId) -> f32 {
        self.wrapped_child(layout, element)
            .map_or(0.0, |child| layout.z_index(child))
    }

    /// Whether this element hides its subtree from layout, accessibility, and focus (as `when(false, ...)` does).
    fn is_hidden(&self) -> bool {
        false
    }

    /// Whether this element is flexible space, which stacks give no default gap next to and fill
    /// last.
    fn is_spacer(&mut self, layout: &mut Layout<'_>, element: ElementId) -> bool {
        self.wrapped_child(layout, element)
            .is_some_and(|child| layout.is_spacer(child))
    }

    /// Whether a layout around this element leaves it out and sees what is inside it instead, as
    /// [`Layout::layout_children`] does: it takes no space and no gap.
    fn flattened_by_layouts(&self) -> bool {
        false
    }

    /// The handler of events the element has, if it has one.
    fn event_binding(&self) -> Option<EventBinding> {
        None
    }

    /// Whether hit testing visits this element and its subtree.
    fn allows_hit_testing(&self) -> bool {
        true
    }

    /// Whether hit testing clips this element's subtree to its drawn frame.
    fn clips_hit_testing(&self) -> bool {
        false
    }

    /// Whether what is in this element is drawn only within its frame.
    fn clips_drawing(&self) -> bool {
        false
    }

    /// Which of its `children` hit testing visits, what is behind the others first.
    fn hit_order(&self, children: Vec<ElementId>) -> Vec<ElementId> {
        children
    }

    /// Whether this element, with nothing inside it, takes hits across its drawn frame, and not only on
    /// a line in it (as a shape with a stroke and no fill does).
    fn fills_hit_frame(&self) -> bool {
        true
    }

    /// Whether this element itself takes hits across its whole drawn frame even when its children
    /// have gaps (as `content_shape` does).
    fn covers_hit_frame(&self) -> bool {
        false
    }

    /// How this element contributes to or carves out window drag regions.
    fn drag_region_role(&self) -> DragRegionRole {
        match self.event_binding() {
            Some(binding) => {
                if binding
                    .handler
                    .try_borrow()
                    .is_ok_and(|handler| handler.drags_window())
                {
                    DragRegionRole::Drag
                } else {
                    DragRegionRole::Block
                }
            }
            None => DragRegionRole::Pass,
        }
    }

    /// What the element is to a screen reader: its role, its name, its value and what it can do. The
    /// default is nothing, which makes it transparent: what is inside is seen in its place. Runs
    /// inside a borrow of the tree, so it must only read what the element keeps, without tracking.
    fn accessibility(&self, _info: &mut crate::accessibility::AccessibilityInfo) {}

    /// What a screen reader asked of the element, if it does it: the work to do, which runs
    /// outside the borrow of the tree, as app code does.
    fn accessibility_action(
        &mut self,
        _action: &crate::accessibility::AccessibilityAction,
    ) -> Option<Box<dyn FnOnce()>> {
        None
    }

    /// Whether the element is about its first child, and the others only go with that: they decorate it, or are shown above
    /// it.
    fn is_about_the_first(&self) -> bool {
        false
    }

    /// The children that are on their way out: still drawn, where they were, but not part of the
    /// layout and not hit. A layout around a flattened element leaves them out.
    fn exiting_children(&self) -> Vec<ElementId> {
        Vec::new()
    }

    /// For a transition: whether it was removed and has finished leaving. None for any other element.
    fn exit_finished(&self) -> Option<bool> {
        None
    }

    /// What the `accessibility_*` modifiers set, for an element that holds them.
    fn accessibility_spec(&self) -> Option<&crate::accessibility::AccessibilitySpec> {
        None
    }

    /// Where the item `key` of a lazy list is along the list, if the element is one that has it.
    fn item_offset(
        &self,
        _key: &crate::view::foreach::ItemKey,
    ) -> Option<(elg_geometry::Axis, f32)> {
        None
    }

    /// The lists inside that make their rows by what shows, which are laid out again when it
    /// changes.
    fn lists(&self) -> Vec<ElementId> {
        Vec::new()
    }

    /// Brings `rect`, a place of something inside the element as it is drawn now and in the space
    /// that the element is laid out in, into sight, by scrolling. Returns whether anything moved.
    fn reveal(&mut self, _rect: elg_geometry::Rect) -> bool {
        false
    }

    /// What a tool that shows the tree is told of the element, besides its name: a detail, and
    /// properties. Runs inside a borrow of the tree, so it must only read what the element keeps,
    /// without tracking.
    fn inspect(&self, _out: &mut crate::accessibility::inspect::Inspection) {}

    /// How far what is inside the element is drawn, and hit, from where it was laid out.
    fn content_offset(&self) -> Point {
        Point::default()
    }

    /// Whether `content_offset` is how far the user scrolled what is inside the element.
    fn scrolls_content(&self) -> bool {
        false
    }

    /// The sizes kept for the element were dropped: it, or something inside it, changed. Runs
    /// inside a borrow of the tree, so it must only set what the element remembers.
    fn layout_invalidated(&mut self) {}

    /// Places the children of the element. `bounds` is where the element was placed.
    fn arrange(
        &mut self,
        _layout: &mut Layout<'_>,
        _element: ElementId,
        _bounds: elg_geometry::Rect,
        _proposal: ProposedSize,
    ) {
    }
}

/// What changing a property of an element asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Nothing that is kept needs to be made again.
    None,
    /// What it draws is different, so a frame is needed; layout is as it was.
    Paint,
    /// Its size, or where its children go, may be different: sizes kept for it and what is
    /// above it are dropped, and the next layout visits them.
    Layout,
    /// The same, and the place it moves to is not glided to: for content that cannot morph, as
    /// text whose characters changed.
    LayoutSnapping,
}

/// Said by the content of a window that has something of the window beside it, as a menu bar.
pub(crate) struct WindowContentKey;

impl LayoutKey for WindowContentKey {
    type Value = ();

    const NAME: &'static str = "elg.window_content";

    fn default_value() {}
}

pub(crate) struct Content {
    /// Taken out while one of its methods runs, so that it can be given the tree.
    pub(crate) kind: Option<Box<dyn ElementKind>>,
    pub(crate) parent: Option<ElementId>,
    pub(crate) children: Vec<ElementId>,
    pub(crate) layout: LayoutState,
    /// What the view says to the layout it is a child of, by the name of the key and the type of
    /// the value.
    pub(crate) layout_values: Vec<(String, std::any::TypeId, Rc<dyn Any>)>,
    /// The bindings of its properties that a view of its kind gives new props when it updates it in place, by name
    /// (`LowerContext::bind_as`).
    pub(crate) bindings: Bindings,
    /// What the components that it stands for keep to run their bodies again, the outermost first: a component
    /// is the element that its body makes, so one element can be several, one inside the other.
    pub(crate) components: Vec<Rc<dyn Any>>,
    /// What its view made, where it was made apart from what is around it (a child that an update made again): it
    /// ends with the element.
    pub(crate) owned: Option<elg_reactive::Scope>,
}

struct Slot {
    generation: u32,
    content: Option<Content>,
}

/// The bindings an element keeps, by name (`Content::bindings`).
pub(crate) type Bindings = Vec<(&'static str, Rc<dyn Any>)>;

/// What is taken out of the tree with a subtree, to be dropped outside the borrow of the tree.
#[derive(Default)]
struct Taken {
    scopes: Vec<elg_reactive::Scope>,
    kinds: Vec<Box<dyn ElementKind>>,
    /// The bindings and the components of each element.
    held: Vec<(Bindings, Vec<Rc<dyn Any>>)>,
    syncs: Vec<Rc<dyn Fn()>>,
    after_paint: Vec<Rc<dyn Fn()>>,
    size_observers: Vec<Rc<crate::layout::size_observer::SizeObserver>>,
}

/// The arena. Use it through a [`TreeRef`].
#[derive(Default)]
pub struct Tree {
    slots: Vec<Slot>,
    free: Vec<u32>,
    /// How many event dispatches are going on.
    dispatching: u32,
    /// Removals asked for while dispatching.
    pending: Vec<ElementId>,
    /// The elements made since each recording that is going on began.
    recordings: Vec<Vec<ElementId>>,
    /// Something changed that a frame has to show.
    changed: bool,
    /// What elements that make their children as they are laid out do about it, outside the layout.
    syncs: std::collections::HashMap<ElementId, Rc<dyn Fn()>>,
    /// What elements do once a frame has been painted, outside the pass: they ask where things are
    /// drawn, which they cannot while it goes on.
    after_paint: std::collections::HashMap<ElementId, Rc<dyn Fn()>>,
    /// The elements whose size is told to observers, once placed.
    pub(crate) size_observers:
        std::collections::HashMap<ElementId, Vec<Rc<crate::layout::size_observer::SizeObserver>>>,
    /// The elements that asked, in the layout that is going on or was, to be synced.
    pub(crate) pending_syncs: Vec<ElementId>,
    /// Monotonic counter bumped whenever elements are added, removed, or reordered.
    structure_revision: u64,
    /// Monotonic counter bumped whenever an element's placed frame changes.
    layout_revision: u64,
    /// Root layout direction inherited from the mount environment.
    root_layout_direction: elg_geometry::LayoutDirection,
    /// Root reduced-motion preference inherited from the mount environment.
    root_reduced_motion: bool,
}

impl Tree {
    /// How far what is inside the element is drawn from where it was laid out, by the element alone.
    pub(crate) fn content_offset(&self, id: ElementId) -> Point {
        self.get(id)
            .and_then(|content| content.kind.as_ref())
            .map_or(Point::default(), |kind| kind.content_offset())
    }

    /// The animation of the nearest `animation` modifier around the element that fired in this
    /// update, if there is one.
    pub(crate) fn implicit_animation(&self, id: ElementId) -> Option<Rc<elg_animation::Animation>> {
        let mut at = Some(id);

        while let Some(current) = at {
            let content = self.get(current)?;

            if let Some(implicit) = content
                .layout
                .implicit
                .iter()
                .find(|implicit| implicit.fired())
            {
                return Some(Rc::new(implicit.animation.clone()));
            }

            at = content.parent;
        }

        None
    }

    /// Whether the layout of the element glides when it is animated: as the nearest element that
    /// says so, among it and what it is inside, and by default it does.
    pub(crate) fn animates_layout(&self, id: ElementId) -> bool {
        let mut at = Some(id);

        while let Some(current) = at {
            let Some(content) = self.get(current) else {
                break;
            };

            if let Some(animates) = content.layout.animates {
                return animates;
            }

            at = content.parent;
        }

        true
    }

    /// Horizontal layout direction for `id`: the nearest ancestor override, falling back to the
    /// tree's root layout direction.
    pub(crate) fn layout_direction(&self, id: ElementId) -> elg_geometry::LayoutDirection {
        let mut at = Some(id);

        while let Some(current) = at {
            let Some(content) = self.get(current) else {
                break;
            };

            if let Some(direction) = content.layout.layout_direction {
                return direction;
            }

            at = content.parent;
        }

        self.root_layout_direction
    }

    /// Whether reduced motion is active for `id`: the nearest ancestor override, falling back to
    /// the tree's root setting or the active frame-level [`elg_animation::ReducedMotionScope`].
    pub(crate) fn is_reduced_motion(&self, id: ElementId) -> bool {
        let mut at = Some(id);

        while let Some(current) = at {
            let Some(content) = self.get(current) else {
                break;
            };

            if let Some(reduced) = content.layout.reduced_motion {
                return reduced;
            }

            at = content.parent;
        }

        self.root_reduced_motion || elg_animation::reduced_motion_active()
    }

    /// Invalidates layout for `id`, all of its descendants, and all of its ancestors. Used when an
    /// inherited layout property such as `LayoutDirection` changes on a subtree.
    pub(crate) fn invalidate_layout_subtree(&mut self, id: ElementId) {
        let mut stack = vec![id];

        while let Some(current) = stack.pop() {
            if let Some(content) = self.get_mut(current) {
                content.layout.needs_arrange = true;
                content.layout.size_cache.clear();
                if let Some(kind) = content.kind.as_mut() {
                    kind.layout_invalidated();
                }
                stack.extend(content.children.iter().copied());
            }
        }

        self.invalidate_layout(id);
    }

    fn insert(&mut self, kind: Box<dyn ElementKind>) -> ElementId {
        let content = Content {
            kind: Some(kind),
            parent: None,
            children: Vec::new(),
            layout: LayoutState::default(),
            layout_values: Vec::new(),
            bindings: Vec::new(),
            components: Vec::new(),
            owned: None,
        };

        let id = if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];

            slot.content = Some(content);

            ElementId {
                index,
                generation: slot.generation,
            }
        } else {
            self.slots.push(Slot {
                generation: 0,
                content: Some(content),
            });

            ElementId {
                index: (self.slots.len() - 1) as u32,
                generation: 0,
            }
        };

        for recording in &mut self.recordings {
            recording.push(id);
        }

        self.changed = true;
        self.structure_revision = self.structure_revision.wrapping_add(1);

        id
    }

    pub(crate) fn get(&self, id: ElementId) -> Option<&Content> {
        let slot = self.slots.get(id.index as usize)?;

        if slot.generation == id.generation {
            slot.content.as_ref()
        } else {
            None
        }
    }

    pub(crate) fn get_mut(&mut self, id: ElementId) -> Option<&mut Content> {
        let slot = self.slots.get_mut(id.index as usize)?;

        if slot.generation == id.generation {
            slot.content.as_mut()
        } else {
            None
        }
    }

    pub(crate) fn raw_access_of(&self, id: ElementId) -> Option<crate::accessibility::RawAccess> {
        let content = self.get(id)?;
        let kind = content.kind.as_ref()?;
        let mut info = crate::accessibility::AccessibilityInfo::default();

        kind.accessibility(&mut info);

        // What is hidden or on its way out is gone for a screen reader, as it is for the pointer:
        // exiting children are only drawn until their transition is over, and their scope has ended.
        let children = if kind.is_hidden() {
            Vec::new()
        } else {
            let exiting = kind.exiting_children();
            content
                .children
                .iter()
                .copied()
                .filter(|child| !exiting.contains(child))
                .collect()
        };

        Some(crate::accessibility::RawAccess {
            info,
            spec: kind.accessibility_spec().cloned(),
            children,
            // Drawn frame (two-frames invariant) and child content offset for O(N) shift accumulation.
            frame: content.layout.shown.current(),
            content_offset: kind.content_offset(),
        })
    }

    /// Takes the owned scopes of `id` and its descendants, descendants before ancestors, while the
    /// elements are still in the tree so `on_scope_end` hooks run before elements are removed.
    fn take_subtree_scopes(&mut self, id: ElementId) -> Vec<elg_reactive::Scope> {
        let mut order = Vec::new();
        let mut stack = vec![id];

        while let Some(next) = stack.pop() {
            if let Some(content) = self.get(next) {
                // Push children in reverse so `order` visits siblings in creation order, and
                // reversing `order` ends descendants before ancestors and later siblings before earlier ones.
                stack.extend(content.children.iter().rev().copied());
                order.push(next);
            }
        }

        let mut scopes = Vec::new();

        for id in order.into_iter().rev() {
            if let Some(content) = self.get_mut(id)
                && let Some(scope) = content.owned.take()
            {
                scopes.push(scope);
            }
        }

        scopes
    }

    /// Bumps the layout revision counter so live inspection tools know a frame moved or resized.
    pub(crate) fn bump_layout_revision(&mut self) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
    }

    /// Takes `id` and everything below it out of the tree, children before their parents.
    fn take_subtree(&mut self, id: ElementId) -> Taken {
        self.structure_revision = self.structure_revision.wrapping_add(1);
        let parent = self.get(id).and_then(|content| content.parent);

        if let Some(parent) = parent.and_then(|parent| self.get_mut(parent)) {
            parent.children.retain(|child| *child != id);
        }

        // Parents first, then reversed, so that every element comes after its descendants.
        let mut order = Vec::new();
        let mut stack = vec![id];

        while let Some(next) = stack.pop() {
            if let Some(content) = self.get(next) {
                // Push children in reverse so `order` visits siblings in creation order, and
                // reversing `order` ends descendants before ancestors and later siblings before earlier ones.
                stack.extend(content.children.iter().rev().copied());
                order.push(next);
            }
        }

        let mut taken = Taken::default();

        for id in order.into_iter().rev() {
            let slot = &mut self.slots[id.index as usize];

            if let Some(content) = slot.content.take() {
                if let Some(sync) = self.syncs.remove(&id) {
                    taken.syncs.push(sync);
                }

                if let Some(after) = self.after_paint.remove(&id) {
                    taken.after_paint.push(after);
                }

                if let Some(observers) = self.size_observers.remove(&id) {
                    taken.size_observers.extend(observers);
                }

                taken.scopes.extend(content.owned);
                taken.kinds.extend(content.kind);
                taken.held.push((content.bindings, content.components));
                slot.generation = slot.generation.wrapping_add(1);
                self.free.push(id.index);
            }
        }

        // What was around it is laid out again without it.
        if let Some(parent) = parent {
            self.invalidate_layout(parent);
        }

        self.changed = true;

        taken
    }

    /// Runs `f` with the element's behaviour taken out of the tree, so that it can be given the
    /// tree, and puts it back whether `f` returns or panics. `None` when the element is gone or its
    /// behaviour is already out.
    pub(crate) fn with_taken<R>(
        &mut self,
        id: ElementId,
        f: impl FnOnce(&mut Tree, &mut dyn ElementKind) -> R,
    ) -> Option<R> {
        let mut kind = self.get_mut(id)?.kind.take()?;
        let result = catch_unwind(AssertUnwindSafe(|| f(self, kind.as_mut())));

        if let Some(content) = self.get_mut(id) {
            content.kind = Some(kind);
        }

        match result {
            Ok(result) => Some(result),
            Err(payload) => resume_unwind(payload),
        }
    }

    /// Drops what is kept of the sizes of every element, and has the next layout visit all of them:
    /// something that all of them may have measured with changed, such as a font that arrived.
    pub(crate) fn invalidate_all_layout(&mut self) {
        self.changed = true;

        for content in self
            .slots
            .iter_mut()
            .filter_map(|slot| slot.content.as_mut())
        {
            content.layout.needs_arrange = true;
            content.layout.size_cache.clear();

            if let Some(kind) = content.kind.as_mut() {
                kind.layout_invalidated();
            }
        }
    }

    /// Drops what is kept of the sizes of the element and of everything above it, and has the next
    /// layout visit them.
    pub(crate) fn invalidate_layout(&mut self, id: ElementId) {
        let mut next = Some(id);

        // What is laid out again is drawn again.
        self.changed = true;

        while let Some(id) = next {
            let Some(content) = self.get_mut(id) else {
                break;
            };

            content.layout.needs_arrange = true;
            content.layout.size_cache.clear();

            if let Some(kind) = content.kind.as_mut() {
                kind.layout_invalidated();
            }

            next = content.parent;
        }
    }
}

/// What a call on a tree that a layout pass has borrowed says.
const BUSY: &str = "the tree of a window cannot be used while it is being laid out";

/// The tree of a window, shared by what mounts into it and what acts on it.
#[derive(Clone, Default)]
pub struct TreeRef(Rc<RefCell<Tree>>);

/// A tree that does not keep it alive.
#[derive(Clone)]
pub struct WeakTreeRef(Weak<RefCell<Tree>>);

impl WeakTreeRef {
    pub fn upgrade(&self) -> Option<TreeRef> {
        self.0.upgrade().map(TreeRef)
    }
}

impl TreeRef {
    pub fn new() -> Self {
        Self::default()
    }

    /// Borrows the tree for one call. A call made while a layout pass has the tree is a mistake of
    /// the code that made it, and says so.
    pub(crate) fn borrow(&self) -> Ref<'_, Tree> {
        self.0.try_borrow().unwrap_or_else(|_| throw_usage(BUSY))
    }

    pub(crate) fn borrow_mut(&self) -> RefMut<'_, Tree> {
        self.0
            .try_borrow_mut()
            .unwrap_or_else(|_| throw_usage(BUSY))
    }

    pub fn downgrade(&self) -> WeakTreeRef {
        WeakTreeRef(Rc::downgrade(&self.0))
    }

    /// Adds an element that has no parent yet.
    pub fn insert(&self, kind: impl ElementKind) -> ElementId {
        self.borrow_mut().insert(Box::new(kind))
    }

    /// What a screen reader is to know of the element, if it is there.
    /// Clones `AccessibilitySpec` out of the tree borrow before resolving app `Prop` closures.
    pub(crate) fn access_of(&self, id: ElementId) -> Option<crate::accessibility::Access> {
        let raw = self.borrow().raw_access_of(id)?;

        Some(crate::accessibility::Access {
            info: raw.info,
            spec: raw.spec.map(|spec| spec.resolve()),
            children: raw.children,
            frame: raw.frame,
            content_offset: raw.content_offset,
        })
    }

    /// Does what a screen reader asked of the element; false when it is gone or cannot.
    pub fn accessibility_action(
        &self,
        id: ElementId,
        action: &crate::accessibility::AccessibilityAction,
    ) -> bool {
        let work = self
            .borrow_mut()
            .with_taken(id, |_, kind| kind.accessibility_action(action))
            .flatten();

        // What it does may be app code, so it runs where the tree is not borrowed.
        match work {
            Some(work) => {
                work();

                true
            }
            None => false,
        }
    }

    /// Every element under `root`, `root` included, an element before what is in it, with its
    /// frame in the window and what its layout was last asked. What is leaving comes after what
    /// stays, and says so.
    pub fn inspect_rows(&self, root: ElementId) -> Vec<crate::accessibility::inspect::InspectRow> {
        let tree = self.borrow();
        let mut rows = Vec::new();
        // What is still to be read: the element, how deep, how far its parent shifts what is in it,
        // and whether it is on its way out.
        let mut next = vec![(root, 0_usize, Point::default(), false)];

        while let Some((id, depth, shift, leaving)) = next.pop() {
            let Some(content) = tree.get(id) else {
                continue;
            };
            let exiting = content
                .kind
                .as_ref()
                .map(|kind| kind.exiting_children())
                .unwrap_or_default();
            let mut info = crate::accessibility::inspect::Inspection::default();

            if let Some(kind) = &content.kind {
                info.name = kind.name().to_owned();
                kind.inspect(&mut info);
            }

            if leaving {
                info.badges.leaving = true;
                info.property("state", "leaving");
            }

            let layout = &content.layout;
            let shown = layout.shown.current();
            let frame = layout.placed.then(|| {
                elg_geometry::Rect::new(
                    shown.x + shift.x,
                    shown.y + shift.y,
                    shown.width,
                    shown.height,
                )
            });
            let target_frame = layout.placed.then(|| {
                elg_geometry::Rect::new(
                    layout.frame.x + shift.x,
                    layout.frame.y + shift.y,
                    layout.frame.width,
                    layout.frame.height,
                )
            });

            // Where it is going, when the layout that moved it is still gliding.
            if layout.placed && layout.frame != shown {
                info.badges.animating = true;
                info.property(
                    "moving to",
                    format!(
                        "{:.0}, {:.0}, {:.0} x {:.0}",
                        layout.frame.x, layout.frame.y, layout.frame.width, layout.frame.height
                    ),
                );
            }

            rows.push(crate::accessibility::inspect::InspectRow {
                id,
                key: id.number(),
                depth,
                children: content.children.len(),
                info,
                frame,
                target_frame,
                proposal: layout.last_proposal,
            });

            let offset = content
                .kind
                .as_ref()
                .map(|kind| kind.content_offset())
                .unwrap_or_default();
            let inside = Point::new(shift.x + offset.x, shift.y + offset.y);

            // Pushed backwards, so that the first is read first.
            for child in exiting.iter().rev() {
                next.push((*child, depth + 1, inside, true));
            }

            for child in content
                .children
                .iter()
                .rev()
                .filter(|child| !exiting.contains(child))
            {
                next.push((*child, depth + 1, inside, false));
            }
        }

        rows
    }

    /// Monotonic `(structure_revision, layout_revision)` counters of the tree.
    pub fn revisions(&self) -> (u64, u64) {
        let tree = self.borrow();
        (tree.structure_revision, tree.layout_revision)
    }

    /// Whether the element is still in the tree.
    pub fn contains(&self, id: ElementId) -> bool {
        self.borrow().get(id).is_some()
    }

    /// Whether the element hides its subtree from layout, focus, and accessibility.
    pub(crate) fn is_hidden(&self, id: ElementId) -> bool {
        self.borrow()
            .get(id)
            .and_then(|content| content.kind.as_ref())
            .is_some_and(|kind| kind.is_hidden())
    }

    /// Children of `id` that are visible and active (excluding exiting transition children and
    /// children of hidden elements).
    pub(crate) fn active_children(&self, id: ElementId) -> Vec<ElementId> {
        let tree = self.borrow();
        let Some(content) = tree.get(id) else {
            return Vec::new();
        };
        let Some(kind) = content.kind.as_ref() else {
            return content.children.clone();
        };

        if kind.is_hidden() {
            return Vec::new();
        }

        let exiting = kind.exiting_children();

        if exiting.is_empty() {
            content.children.clone()
        } else {
            content
                .children
                .iter()
                .copied()
                .filter(|child| !exiting.contains(child))
                .collect()
        }
    }

    /// How many elements the tree has.
    pub fn len(&self) -> usize {
        let tree = self.borrow();

        tree.slots.len() - tree.free.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn parent(&self, id: ElementId) -> Option<ElementId> {
        self.borrow().get(id)?.parent
    }

    /// The children of the element, in order; none for one that is gone.
    pub fn children(&self, id: ElementId) -> Vec<ElementId> {
        self.borrow()
            .get(id)
            .map(|content| content.children.clone())
            .unwrap_or_default()
    }

    /// The child that the element is about: its only one, the one that others go with, or the one that says that it is the
    /// content of the window. None where it has several beside each other. A child on its way out does not count.
    pub(crate) fn content_of(&self, id: ElementId) -> Option<ElementId> {
        let children = {
            let tree = self.borrow();
            let content = tree.get(id)?;
            let kind = content.kind.as_ref()?;

            if kind.is_about_the_first() {
                return content.children.first().copied();
            }

            let exiting = kind.exiting_children();

            content
                .children
                .iter()
                .copied()
                .filter(|child| !exiting.contains(child))
                .collect::<Vec<_>>()
        };

        match children[..] {
            [only] => Some(only),
            _ => children.into_iter().find(|child| {
                self.borrow().get(*child).is_some_and(|child| {
                    child
                        .layout_values
                        .iter()
                        .any(|(name, _, _)| name == WindowContentKey::NAME)
                })
            }),
        }
    }

    /// What kind the element is; `None` for one that is gone.
    pub fn name(&self, id: ElementId) -> Option<&'static str> {
        self.borrow().get(id)?.kind.as_ref().map(|kind| kind.name())
    }

    /// Makes `child` the last child of `parent`. Does nothing when either is gone or `child`
    /// already has a parent.
    pub fn attach(&self, parent: ElementId, child: ElementId) {
        let mut tree = self.borrow_mut();

        if tree.get(parent).is_none() || tree.get(child).is_none_or(|c| c.parent.is_some()) {
            return;
        }

        // An element under itself would never end: not above, and not itself.
        let mut above = Some(parent);

        while let Some(id) = above {
            if id == child {
                throw_usage("an element cannot be put under itself or under one of its children");
            }

            above = tree.get(id).and_then(|content| content.parent);
        }

        if let Some(content) = tree.get_mut(child) {
            content.parent = Some(parent);
        }

        if let Some(content) = tree.get_mut(parent) {
            content.children.push(child);
        }

        tree.structure_revision = tree.structure_revision.wrapping_add(1);
        tree.invalidate_layout(parent);
    }

    /// Asks, outside a layout, for `id` to be synced after the next one.
    pub(crate) fn request_sync(&self, id: ElementId) {
        self.borrow_mut().pending_syncs.push(id);
    }

    /// The first list inside `root`, `root` included, that has the item `key`: it, which way it
    /// goes, and how far along that is the item, as far as it is known.
    pub(crate) fn item_offset(
        &self,
        root: ElementId,
        key: &crate::view::foreach::ItemKey,
    ) -> Option<(ElementId, elg_geometry::Axis, f32)> {
        let mut pending = vec![root];

        while let Some(id) = pending.pop() {
            let found = self
                .borrow()
                .get(id)
                .and_then(|content| content.kind.as_ref())
                .and_then(|kind| kind.item_offset(key));

            if let Some((axis, offset)) = found {
                return Some((id, axis, offset));
            }

            pending.extend(self.children(id));
        }

        None
    }

    /// What is done for `id` when it asks to be synced: it makes and ends its children, which a layout
    /// that has the tree cannot do.
    pub(crate) fn register_sync(&self, id: ElementId, sync: Rc<dyn Fn()>) {
        self.borrow_mut().syncs.insert(id, sync);
    }

    /// What is done for `id` after each frame is painted, until it is removed.
    pub(crate) fn register_after_paint(&self, id: ElementId, after: Rc<dyn Fn()>) {
        self.borrow_mut().after_paint.insert(id, after);
    }

    /// Does what the elements that asked in the last layout want done, outside it. Returns whether
    /// any did, in which case the layout is to be done again.
    pub fn run_syncs(&self) -> bool {
        elg_core::elg_zone!("syncs (elements made or ended in layout)");

        let asked: Vec<ElementId> = std::mem::take(&mut self.borrow_mut().pending_syncs);
        let mut done = false;

        let mut seen = Vec::new();

        for id in asked {
            if seen.contains(&id) {
                continue;
            }

            seen.push(id);

            let sync = self.borrow().syncs.get(&id).cloned();

            if let Some(sync) = sync
                && self.contains(id)
            {
                sync();

                done = true;
            }
        }

        done
    }

    /// Lays `root` out for `proposal` at `position`, and again while elements that make their children
    /// as they are laid out ask to, up to a few times.
    pub fn place_settled(&self, root: ElementId, position: Point, proposal: ProposedSize) {
        for _ in 0..8 {
            self.size_that_fits(root, proposal);
            self.place(root, position, proposal);

            if !self.run_syncs() {
                break;
            }
        }
    }

    /// Puts the children of `parent` in `order`, which is some of them. Those it leaves out, which
    /// are waiting to be removed, stay after them.
    pub(crate) fn set_child_order(&self, parent: ElementId, order: &[ElementId]) {
        let mut tree = self.borrow_mut();

        let Some(content) = tree.get_mut(parent) else {
            return;
        };

        // Fast path: the leading children are already in `order` (and `content.children` has no duplicates).
        if order.len() <= content.children.len() && content.children[..order.len()] == *order {
            return;
        }

        let existing: std::collections::HashSet<ElementId> =
            content.children.iter().copied().collect();
        let mut placed: std::collections::HashSet<ElementId> =
            std::collections::HashSet::with_capacity(order.len());
        let mut children: Vec<ElementId> = Vec::with_capacity(content.children.len());

        for &id in order {
            if existing.contains(&id) && placed.insert(id) {
                children.push(id);
            }
        }

        for &id in &content.children {
            if !placed.contains(&id) {
                children.push(id);
            }
        }

        if children == content.children {
            return;
        }

        content.children = children;

        tree.structure_revision = tree.structure_revision.wrapping_add(1);
        tree.invalidate_layout(parent);
    }

    /// Starts noting the elements made, until [`end_recording`](Self::end_recording).
    pub(crate) fn begin_recording(&self) {
        self.borrow_mut().recordings.push(Vec::new());
    }

    /// The elements made since the matching [`begin_recording`](Self::begin_recording).
    pub(crate) fn end_recording(&self) -> Vec<ElementId> {
        self.borrow_mut().recordings.pop().unwrap_or_default()
    }

    /// Whether layouts see through the element, as for an empty view.
    pub(crate) fn is_flattened_by_layouts(&self, id: ElementId) -> bool {
        self.borrow()
            .get(id)
            .and_then(|content| content.kind.as_ref())
            .is_some_and(|kind| kind.flattened_by_layouts())
    }

    /// Changes the element of kind `K` with `f`, and returns what `f` returns. `None` when the
    /// element is gone or is of another kind.
    ///
    /// `f` runs inside a borrow of the tree: it is for setting a property, and must not call back
    /// into the tree or run app code. It does not say that a frame is needed, as
    /// [`update_kind`](Self::update_kind) does with what `f` returns.
    pub fn with_kind_mut<K: ElementKind, R>(
        &self,
        id: ElementId,
        f: impl FnOnce(&mut K) -> R,
    ) -> Option<R> {
        let mut tree = self.borrow_mut();
        let kind: &mut dyn Any = tree.get_mut(id)?.kind.as_mut()?.as_mut();

        kind.downcast_mut::<K>().map(f)
    }

    /// Changes the element of kind `K` with `f`, and does what the change asks for. `None` when the
    /// element is gone or is of another kind. The same rules apply to `f` as for
    /// [`with_kind_mut`](Self::with_kind_mut).
    pub fn update_kind<K: ElementKind>(
        &self,
        id: ElementId,
        f: impl FnOnce(&mut K) -> Change,
    ) -> Option<()> {
        let mut tree = self.borrow_mut();
        let kind: &mut dyn Any = tree.get_mut(id)?.kind.as_mut()?.as_mut();
        let change = f(kind.downcast_mut::<K>()?);

        match change {
            Change::None => {}
            Change::Paint => tree.changed = true,
            Change::Layout => {
                tree.invalidate_layout(id);
                tree.changed = true;
            }
            Change::LayoutSnapping => {
                if let Some(content) = tree.get_mut(id) {
                    content.layout.snap_next = true;
                }

                tree.invalidate_layout(id);
                tree.changed = true;
            }
        }

        Some(())
    }

    /// The handler of events of the element, as it is now; `None` for an element that has none, or
    /// that is gone.
    pub fn event_target(&self, id: ElementId) -> Option<EventTarget> {
        let binding = self.borrow().get(id)?.kind.as_ref()?.event_binding()?;

        Some(EventTarget::new(id, binding))
    }

    /// Says something to the layout the element is a child of: a value for the key `name`. A value
    /// of the same key and type that was said before is replaced.
    pub(crate) fn set_layout_value(
        &self,
        id: ElementId,
        name: &str,
        value: (std::any::TypeId, Rc<dyn Any>),
    ) {
        let mut tree = self.borrow_mut();
        let Some(content) = tree.get_mut(id) else {
            return;
        };

        content
            .layout_values
            .retain(|(key, kind, _)| !(key == name && *kind == value.0));
        content
            .layout_values
            .push((name.to_owned(), value.0, value.1));
    }

    /// Removes the layout value previously set under `name` and `kind`.
    pub(crate) fn remove_layout_value(&self, id: ElementId, name: &str, kind: std::any::TypeId) {
        let mut tree = self.borrow_mut();
        let Some(content) = tree.get_mut(id) else {
            return;
        };

        content
            .layout_values
            .retain(|(key, value_kind, _)| !(key == name && *value_kind == kind));
    }

    /// Scrolls the views that scroll what is around the element `id` far enough that it is in
    /// sight, where it is drawn now, and returns whether any scrolled.
    pub fn reveal(&self, id: ElementId) -> bool {
        match self.frame(id) {
            Some(frame) => self.reveal_rect(id, frame),
            None => false,
        }
    }

    /// The same for `frame`, a rectangle in the space that the element is laid out in, which need
    /// not be where the element is: a place in it that is not made yet.
    pub fn reveal_rect(&self, id: ElementId, frame: elg_geometry::Rect) -> bool {
        let shift = self.drawn_shift(id);
        let drawn = frame.translated(shift.x, shift.y);
        let mut scrolled = false;
        let mut above = self.parent(id);

        while let Some(ancestor) = above {
            // Where it is drawn, in the space that the ancestor is laid out in.
            let outer = self.drawn_shift(ancestor);
            let rect = drawn.translated(-outer.x, -outer.y);

            let mut tree = self.borrow_mut();
            let mut lists = Vec::new();

            if let Some(kind) = tree
                .get_mut(ancestor)
                .and_then(|content| content.kind.as_mut())
                && kind.reveal(rect)
            {
                scrolled = true;
                lists = kind.lists();
            }

            drop(tree);

            // What shows changed, and the lists inside make their rows by it.
            for list in lists {
                self.invalidate_layout(list);
            }

            above = self.parent(ancestor);
        }

        if scrolled {
            self.borrow_mut().changed = true;
        }

        scrolled
    }

    /// How far what is drawn inside the element is from where it was laid out: the offsets of the
    /// elements above it. A point in the window is moved back by it to be where the element was
    /// laid out.
    pub fn drawn_shift(&self, id: ElementId) -> Point {
        let tree = self.borrow();
        let mut shift = Point::default();
        let mut above = tree.get(id).and_then(|content| content.parent);

        while let Some(parent) = above {
            let Some(content) = tree.get(parent) else {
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
        self.borrow().content_offset(id)
    }

    /// Whether the element is one that the user scrolls.
    pub(crate) fn scrolls_content(&self, id: ElementId) -> bool {
        self.borrow()
            .get(id)
            .and_then(|content| content.kind.as_ref())
            .is_some_and(|kind| kind.scrolls_content())
    }

    /// Where the element is in the window, as it is drawn; `None` for one that is gone or was never placed.
    pub(crate) fn drawn_frame(&self, id: ElementId) -> Option<elg_geometry::Rect> {
        let shift = self.drawn_shift(id);

        Some(self.frame(id)?.translated(shift.x, shift.y))
    }

    /// The part of the element's drawn frame that the views around it, such as a scroll view, and the window leave
    /// to be seen; empty when there is none, as in a view that hides what is in it.
    pub(crate) fn frame_in_sight(&self, id: ElementId) -> elg_geometry::Rect {
        let mut seen = self.drawn_frame(id).unwrap_or_default();
        let mut next = Some(id);

        while let Some(current) = next {
            next = self.parent(current);

            if self.is_hidden(current) {
                return elg_geometry::Rect::default();
            }

            let clips = next.is_none()
                || self
                    .borrow()
                    .get(current)
                    .and_then(|content| content.kind.as_ref())
                    .is_some_and(|kind| kind.clips_drawing());

            if clips {
                seen = seen.intersection(self.drawn_frame(current).unwrap_or_default());
            }
        }

        seen
    }

    /// What the element draws is different: a frame is needed.
    pub fn invalidate_paint(&self, id: ElementId) {
        let mut tree = self.borrow_mut();

        if tree.get(id).is_some() {
            tree.changed = true;
        }
    }

    /// Something that affects the size of every element may have changed (a font that arrived): all
    /// the sizes that are kept are dropped, and the next layout visits every element.
    pub fn invalidate_all_layout(&self) {
        self.borrow_mut().invalidate_all_layout();
    }

    /// Something that affects the size of the element changed: sizes kept for it and what is above
    /// it are dropped.
    pub fn invalidate_layout(&self, id: ElementId) {
        self.borrow_mut().invalidate_layout(id);
    }

    /// Runs one layout pass: the tree is borrowed for all of it, and effects wait until it is
    /// over.
    pub fn layout<R>(&self, f: impl FnOnce(&mut Layout<'_>) -> R) -> R {
        let _defer = DeferEffects::new();
        let mut tree = self.borrow_mut();

        f(&mut Layout::new(&mut tree))
    }

    /// The elements a point hits, outermost first, or none when it hits nothing. Points are in the
    /// coordinates elements were placed in.
    pub fn hit_test(&self, root: ElementId, point: Point) -> Vec<ElementId> {
        elg_core::elg_zone!("hit test");

        self.layout(|layout| {
            let mut path = Vec::new();

            layout.hit_test(root, point, &mut path);

            path
        })
    }

    /// The elements that a scroll or a pinch at a point goes to, outermost first. These are the ones
    /// that a press there hits, except beside an open popover or menu: a press there is that one's, which it
    /// closes, and what is behind it still scrolls.
    pub fn hit_test_scroll(&self, root: ElementId, point: Point) -> Vec<ElementId> {
        elg_core::elg_zone!("hit test");

        let _defer = DeferEffects::new();
        let mut tree = self.borrow_mut();
        let mut path = Vec::new();

        Layout::for_scrolls(&mut tree).hit_test(root, point, &mut path);

        path
    }

    /// The size the element takes for `proposal`.
    pub fn size_that_fits(&self, id: ElementId, proposal: ProposedSize) -> Size {
        self.layout(|layout| layout.size_that_fits(id, proposal))
    }

    /// Sizes the element for `proposal`, puts it at `position` and places what is inside it.
    pub fn place(&self, id: ElementId, position: Point, proposal: ProposedSize) {
        self.layout(|layout| layout.place(id, position, proposal));
    }

    /// Where the element is drawn now; `None` for one that is gone or was never placed. While a
    /// layout that moved it is animated, that is on the way to [`target_frame`](Self::target_frame).
    pub fn frame(&self, id: ElementId) -> Option<elg_geometry::Rect> {
        let tree = self.borrow();
        let layout = &tree.get(id)?.layout;

        layout.placed.then(|| layout.shown.current())
    }

    /// Whether the element already has an explicit layout animation setting.
    pub(crate) fn has_animates_layout(&self, id: ElementId) -> bool {
        self.borrow()
            .get(id)
            .is_some_and(|content| content.layout.animates.is_some())
    }

    /// Whether the layouts of the element and of what is inside it glide when they are animated;
    /// `None` leaves it to what is around it.
    pub(crate) fn set_animates_layout(&self, id: ElementId, animates: Option<bool>) {
        // The view nearest the element has the say.
        if let Some(content) = self.borrow_mut().get_mut(id)
            && content.layout.animates.is_none()
        {
            content.layout.animates = animates;
        }
    }

    /// Overwrites the element's layout animation setting in place.
    pub(crate) fn replace_animates_layout(&self, id: ElementId, animates: Option<bool>) {
        if let Some(content) = self.borrow_mut().get_mut(id) {
            content.layout.animates = animates;
        }
    }

    pub(crate) fn has_layout_direction(&self, id: ElementId) -> bool {
        self.borrow()
            .get(id)
            .is_some_and(|content| content.layout.layout_direction.is_some())
    }

    pub(crate) fn replace_layout_direction(
        &self,
        id: ElementId,
        direction: Option<elg_geometry::LayoutDirection>,
    ) -> bool {
        if let Some(content) = self.borrow_mut().get_mut(id) {
            let changed = content.layout.layout_direction != direction;
            content.layout.layout_direction = direction;
            return changed;
        }

        false
    }

    pub(crate) fn set_root_layout_direction(
        &self,
        direction: elg_geometry::LayoutDirection,
    ) -> bool {
        let mut tree = self.borrow_mut();
        let changed = tree.root_layout_direction != direction;
        tree.root_layout_direction = direction;
        changed
    }

    pub(crate) fn has_reduced_motion(&self, id: ElementId) -> bool {
        self.borrow()
            .get(id)
            .is_some_and(|content| content.layout.reduced_motion.is_some())
    }

    pub(crate) fn replace_reduced_motion(&self, id: ElementId, reduced: Option<bool>) {
        if let Some(content) = self.borrow_mut().get_mut(id) {
            content.layout.reduced_motion = reduced;
        }
    }

    pub(crate) fn set_root_reduced_motion(&self, reduced: bool) {
        self.borrow_mut().root_reduced_motion = reduced;
    }

    pub(crate) fn is_reduced_motion(&self, id: ElementId) -> bool {
        self.borrow().is_reduced_motion(id)
    }

    pub(crate) fn invalidate_layout_subtree(&self, id: ElementId) {
        self.borrow_mut().invalidate_layout_subtree(id);
    }

    /// Adapts `animation` for `id` under reduced motion: if reduced motion is active and the
    /// animation respects reduced motion, returns its shortened form; otherwise keeps it as-is.
    pub(crate) fn effective_animation(
        &self,
        id: ElementId,
        animation: Option<Rc<elg_animation::Animation>>,
    ) -> Option<Rc<elg_animation::Animation>> {
        let anim = animation?;

        if self.is_reduced_motion(id) && anim.respects_reduced_motion() {
            Some(Rc::new(anim.reduced()))
        } else {
            Some(anim)
        }
    }

    /// The animation of the nearest `animation` modifier around the element that fired in this
    /// update, if there is one.
    pub(crate) fn implicit_animation_of(
        &self,
        id: ElementId,
    ) -> Option<Rc<elg_animation::Animation>> {
        self.borrow().implicit_animation(id)
    }

    /// Makes the layout of the element and of what is inside it animate with `implicit` in the
    /// updates where it fires.
    pub(crate) fn set_implicit_animation(
        &self,
        id: ElementId,
        implicit: Rc<elg_animation::ImplicitAnimation>,
    ) {
        if let Some(content) = self.borrow_mut().get_mut(id) {
            content.layout.implicit.push(implicit);
        }
    }

    /// Replaces `old` in `id`'s implicit animation list with `new`, preserving order.
    pub(crate) fn replace_implicit_animation(
        &self,
        id: ElementId,
        old: &Rc<elg_animation::ImplicitAnimation>,
        new: Rc<elg_animation::ImplicitAnimation>,
    ) {
        if let Some(content) = self.borrow_mut().get_mut(id)
            && let Some(slot) = content
                .layout
                .implicit
                .iter_mut()
                .find(|entry| Rc::ptr_eq(entry, old))
        {
            *slot = new;
        }
    }

    /// Moves a registered size observer from `from` to `to` when an inner component replaces its element.
    pub(crate) fn move_size_observer(
        &self,
        from: ElementId,
        to: ElementId,
        observer: &Rc<crate::layout::size_observer::SizeObserver>,
    ) {
        let mut tree = self.borrow_mut();

        if let Some(list) = tree.size_observers.get_mut(&from) {
            list.retain(|entry| !Rc::ptr_eq(entry, observer));

            if list.is_empty() {
                tree.size_observers.remove(&from);
            }
        }

        tree.size_observers
            .entry(to)
            .or_default()
            .push(observer.clone());
    }

    /// Where the element was last placed to be; `None` for one that is gone or was never placed.
    pub fn target_frame(&self, id: ElementId) -> Option<elg_geometry::Rect> {
        let tree = self.borrow();
        let layout = &tree.get(id)?.layout;

        layout.placed.then_some(layout.frame)
    }

    /// Whether something changed that a frame has to show, since this was last asked; asking
    /// clears it. A change of what is drawn, of layout, or of which elements there are counts.
    pub fn take_changed(&self) -> bool {
        std::mem::take(&mut self.borrow_mut().changed)
    }

    /// What the element and what is inside it draw, at `scale` pixels to a point.
    pub fn paint(&self, root: ElementId, scale: f32) -> DisplayList {
        let list = self.layout(|layout| {
            let mut list = DisplayList::new(scale);

            layout.paint(root, &mut list);
            list.draw_rings();

            list
        });
        let after: Vec<Rc<dyn Fn()>> = self.borrow().after_paint.values().cloned().collect();

        for after in after {
            after();
        }

        self.notify_render_size(scale);

        list
    }

    /// Whether the element or something inside it needs laying out again.
    pub fn needs_arrange(&self, id: ElementId) -> bool {
        self.borrow()
            .get(id)
            .is_some_and(|content| content.layout.needs_arrange)
    }

    /// Ends all owned scopes in the subtree rooted at `id` outside any tree borrow, while the
    /// elements are still in the tree.
    pub(crate) fn end_subtree_scopes(&self, id: ElementId) {
        let scopes = self.borrow_mut().take_subtree_scopes(id);

        for scope in scopes {
            drop(scope);
        }
    }

    /// Runs `f` inside `id`'s owned scope if it has one, otherwise in the current scope.
    pub(crate) fn with_owned_scope<R>(&self, id: ElementId, f: impl FnOnce() -> R) -> R {
        let scope = self
            .borrow_mut()
            .get_mut(id)
            .and_then(|content| content.owned.take());

        let Some(scope) = scope else {
            return f();
        };

        let result = scope.run(f);
        let leftover = {
            let mut tree = self.borrow_mut();

            if let Some(content) = tree.get_mut(id) {
                content.owned.replace(scope)
            } else {
                Some(scope)
            }
        };

        drop(leftover);

        result
    }

    /// Removes the element and what is below it. While an event is dispatched this waits until
    /// the dispatch has ended.
    pub fn remove(&self, id: ElementId) {
        let scopes = {
            let mut tree = self.borrow_mut();

            if tree.dispatching > 0 {
                tree.pending.push(id);

                return;
            }

            tree.take_subtree_scopes(id)
        };

        // End owned scopes before removing the elements they made, outside the tree borrow.
        for scope in scopes {
            drop(scope);
        }

        let taken = self.borrow_mut().take_subtree(id);

        let Taken {
            scopes,
            kinds,
            held,
            syncs,
            after_paint,
            size_observers,
        } = taken;

        for scope in scopes {
            drop(scope);
        }

        drop(syncs);
        drop(after_paint);
        drop(size_observers);
        drop(held);
        drop(kinds);
    }

    /// Keeps `binding` with the element under `name`, in place of one it had of that name.
    pub(crate) fn keep_binding(&self, id: ElementId, name: &'static str, binding: Rc<dyn Any>) {
        if let Some(content) = self.borrow_mut().get_mut(id) {
            content.bindings.retain(|(kept, _)| *kept != name);
            content.bindings.push((name, binding));
        }
    }

    /// The binding the element keeps under `name`.
    pub(crate) fn binding(&self, id: ElementId, name: &'static str) -> Option<Rc<dyn Any>> {
        self.borrow()
            .get(id)?
            .bindings
            .iter()
            .find(|(kept, _)| *kept == name)
            .map(|(_, binding)| binding.clone())
    }

    /// Notes that the element is (also) the component that keeps `mount`, inside the components it already is.
    pub(crate) fn add_component(&self, id: ElementId, mount: Rc<dyn Any>) {
        if let Some(content) = self.borrow_mut().get_mut(id) {
            content.components.insert(0, mount);
        }
    }

    /// What the component the element is keeps, `depth` components inside the outermost.
    pub(crate) fn component(&self, id: ElementId, depth: usize) -> Option<Rc<dyn Any>> {
        self.borrow().get(id)?.components.get(depth).cloned()
    }

    /// Gives the element the scope that what its view made is in, which ends when it is removed.
    pub(crate) fn own_scope(&self, id: ElementId, scope: elg_reactive::Scope) {
        let replaced = self
            .borrow_mut()
            .get_mut(id)
            .and_then(|content| content.owned.replace(scope));

        drop(replaced);
    }

    /// Puts `new`, which has no parent, where `old` is among the children of `parent`, and removes `old`.
    pub(crate) fn replace_child(&self, parent: ElementId, old: ElementId, new: ElementId) {
        if self.put_before(parent, old, new) {
            self.remove(old);
        }
    }

    /// As `replace_child`, for a `new` that goes on with what `old` was made for: it owns the scope that `old` owned.
    pub(crate) fn replace_child_and_keep_scope(
        &self,
        parent: ElementId,
        old: ElementId,
        new: ElementId,
    ) {
        if self.put_before(parent, old, new) {
            let scope = self
                .borrow_mut()
                .get_mut(old)
                .and_then(|content| content.owned.take());

            if let Some(scope) = scope {
                self.own_scope(new, scope);
            }

            self.remove(old);
        }
    }

    /// Puts `new` before `old` among the children of `parent`, and says whether it did: `new` must have no parent, and
    /// `old` this one.
    fn put_before(&self, parent: ElementId, old: ElementId, new: ElementId) -> bool {
        let mut tree = self.borrow_mut();
        let index = tree
            .get(parent)
            .and_then(|content| content.children.iter().position(|child| *child == old));
        let free = tree
            .get(new)
            .is_some_and(|content| content.parent.is_none());

        let (Some(index), true) = (index, free) else {
            return false;
        };

        if let Some(content) = tree.get_mut(new) {
            content.parent = Some(parent);
        }

        if let Some(content) = tree.get_mut(parent) {
            content.children.insert(index, new);
        }

        tree.invalidate_layout(parent);

        true
    }

    /// Marks the start of an event dispatch: elements are not removed until the guard is dropped.
    pub fn begin_dispatch(&self) -> DispatchGuard {
        self.borrow_mut().dispatching += 1;

        DispatchGuard { tree: self.clone() }
    }
}

/// While it lives, removals wait. See [`TreeRef::begin_dispatch`].
pub struct DispatchGuard {
    tree: TreeRef,
}

impl Drop for DispatchGuard {
    fn drop(&mut self) {
        let pending = {
            let mut tree = self.tree.borrow_mut();

            tree.dispatching -= 1;

            if tree.dispatching > 0 {
                return;
            }

            std::mem::take(&mut tree.pending)
        };

        for id in pending {
            self.tree.remove(id);
        }
    }
}

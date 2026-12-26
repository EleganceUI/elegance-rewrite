//! Shared-element / matched-geometry transitions across branches and containers.
//!
//! A [`Namespace`] pairs views that share an identifier (`ItemKey`). Views with `is_source: true`
//! (the default) provide geometry and hand off their drawn window frame to newly arriving views
//! with the same identifier when they unmount during an animated change. Views with
//! `is_source: false` follow the active source's geometry live, gliding smoothly whenever the
//! matched source changes or moves.

use crate::environment::EnvironmentValues;
use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::tree::{Change, ElementId, ElementKind, WeakTreeRef};
use crate::view::foreach::ItemKey;
use crate::view::update::{update_only_child, watch_owned_children};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::{Animation, current_animation, frame_time, layout_animation};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_paint::UnitPoint;
use elg_reactive::{State, current_update, effect, has_scope, on_scope_end, untrack};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

thread_local! {
    static NEXT_NAMESPACE_ID: Cell<u64> = const { Cell::new(1) };
}

/// Identifies a geometry matching [`Namespace`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NamespaceId(u64);

struct SourceRecord {
    element: ElementId,
    /// Target frame in window coordinates (layout frame translated by ancestor `drawn_shift`).
    target_window: Rect,
}

#[derive(Clone)]
struct DepartedRecord {
    element: ElementId,
    /// Drawn frame in window coordinates at the moment of departure.
    drawn_window: Rect,
    properties: MatchedGeometryProperties,
    anchor: UnitPoint,
    /// Active animation when the element departed, if any.
    animation: Option<Rc<Animation>>,
    /// Reactive update number when recorded.
    update: u64,
    /// Frame clock timestamp when recorded.
    frame_time: f64,
    /// Whether the exiting element (if still in the tree) has been animated toward an arriving match.
    exiting_animated: bool,
}

struct FollowerRecord {
    element: ElementId,
    /// Last source target window rect that this follower was arranged against.
    last_matched_window: Option<Rect>,
}

#[derive(Default)]
struct Entry {
    sources: Vec<SourceRecord>,
    departed: Option<DepartedRecord>,
    followers: Vec<FollowerRecord>,
}

impl Entry {
    fn prune_stale_departed(&mut self) {
        if let Some(departed) = &self.departed
            && !is_fresh(departed)
        {
            self.departed = None;
        }
    }

    fn is_empty(&self) -> bool {
        self.sources.is_empty() && self.departed.is_none() && self.followers.is_empty()
    }
}

struct NamespaceInner {
    id: NamespaceId,
    entries: RefCell<HashMap<ItemKey, Entry>>,
}

/// A scoped registry pairing views that participate in matched-geometry transitions.
///
/// Create a namespace with [`Namespace::new`] and pass it (by value or reference) to
/// [`MatchedGeometryExt::matched_geometry`] or [`MatchedGeometryExt::matched_geometry_with`].
/// Inside a component body, [`Namespace::new`] preserves the same namespace across in-place
/// updates. All recorded entries are released automatically as elements unmount and handles drop.
#[derive(Clone)]
pub struct Namespace {
    inner: Rc<NamespaceInner>,
}

impl Namespace {
    /// Creates a geometry namespace. Inside a component body, returns the same namespace across
    /// in-place updates.
    #[track_caller]
    pub fn new() -> Self {
        if has_scope() {
            let state = State::new(Self::fresh());

            state.peek()
        } else {
            Self::fresh()
        }
    }

    fn fresh() -> Self {
        let id = NEXT_NAMESPACE_ID.with(|next| {
            let current = next.get();
            next.set(current.wrapping_add(1).max(1));

            NamespaceId(current)
        });

        Self {
            inner: Rc::new(NamespaceInner {
                id,
                entries: RefCell::new(HashMap::new()),
            }),
        }
    }

    /// The unique identifier of this namespace.
    pub fn id(&self) -> NamespaceId {
        self.inner.id
    }

    fn record_source(
        &self,
        key: &ItemKey,
        element: ElementId,
        target_window: Rect,
    ) -> Vec<ElementId> {
        let mut entries = self.inner.entries.borrow_mut();
        let entry = entries.entry(key.clone()).or_default();

        entry.prune_stale_departed();

        if let Some(existing) = entry.sources.iter_mut().find(|s| s.element == element) {
            existing.target_window = target_window;
        } else {
            entry.sources.push(SourceRecord {
                element,
                target_window,
            });
        }

        // Notify followers whose last arranged source rect differs from the current active source.
        let active = entry.sources.last().map(|s| s.target_window);

        entry
            .followers
            .iter()
            .filter(|f| f.last_matched_window != active)
            .map(|f| f.element)
            .collect()
    }

    fn source_window(&self, key: &ItemKey, exclude: ElementId) -> Option<Rect> {
        let entries = self.inner.entries.borrow();
        let entry = entries.get(key)?;

        entry
            .sources
            .iter()
            .rev()
            .find(|source| source.element != exclude)
            .map(|source| source.target_window)
    }

    fn record_follower(&self, key: &ItemKey, element: ElementId, matched_window: Option<Rect>) {
        let mut entries = self.inner.entries.borrow_mut();
        let entry = entries.entry(key.clone()).or_default();

        entry.prune_stale_departed();

        if let Some(existing) = entry.followers.iter_mut().find(|f| f.element == element) {
            existing.last_matched_window = matched_window;
        } else {
            entry.followers.push(FollowerRecord {
                element,
                last_matched_window: matched_window,
            });
        }
    }

    fn depart_source(
        &self,
        key: &ItemKey,
        element: ElementId,
        drawn_window: Option<Rect>,
        properties: MatchedGeometryProperties,
        anchor: UnitPoint,
        animation: Option<Rc<Animation>>,
    ) -> Vec<ElementId> {
        let mut entries = self.inner.entries.borrow_mut();
        let entry = entries.entry(key.clone()).or_default();

        entry.prune_stale_departed();
        entry.sources.retain(|source| source.element != element);

        if let Some(drawn_window) = drawn_window
            && rect_is_finite(drawn_window)
        {
            entry.departed = Some(DepartedRecord {
                element,
                drawn_window,
                properties,
                anchor,
                animation,
                update: current_update(),
                frame_time: frame_time(),
                exiting_animated: false,
            });
        }

        let followers: Vec<ElementId> = entry.followers.iter().map(|f| f.element).collect();

        if entry.is_empty() {
            entries.remove(key);
        }

        followers
    }

    fn remove_follower(&self, key: &ItemKey, element: ElementId) {
        let mut entries = self.inner.entries.borrow_mut();

        if let Some(entry) = entries.get_mut(key) {
            entry.prune_stale_departed();
            entry.followers.retain(|f| f.element != element);

            if entry.is_empty() {
                entries.remove(key);
            }
        }
    }

    fn remove_member(&self, key: &ItemKey, element: ElementId) {
        let mut entries = self.inner.entries.borrow_mut();

        if let Some(entry) = entries.get_mut(key) {
            entry.prune_stale_departed();
            entry.sources.retain(|s| s.element != element);
            entry.followers.retain(|f| f.element != element);

            if entry.is_empty() {
                entries.remove(key);
            }
        }
    }

    fn fresh_departed(&self, key: &ItemKey, exclude: ElementId) -> Option<DepartedRecord> {
        let mut entries = self.inner.entries.borrow_mut();
        let entry = entries.get_mut(key)?;

        entry.prune_stale_departed();

        let found = entry
            .departed
            .as_ref()
            .filter(|departed| departed.element != exclude)
            .cloned();

        if entry.is_empty() {
            entries.remove(key);
        }

        found
    }

    fn mark_departed_exiting_animated(&self, key: &ItemKey, departed_element: ElementId) {
        let mut entries = self.inner.entries.borrow_mut();

        if let Some(entry) = entries.get_mut(key)
            && let Some(departed) = entry.departed.as_mut()
            && departed.element == departed_element
        {
            departed.exiting_animated = true;
        }
    }

    #[cfg(test)]
    fn active_entry_count(&self) -> usize {
        let mut entries = self.inner.entries.borrow_mut();

        entries.retain(|_, entry| {
            entry.prune_stale_departed();
            !entry.is_empty()
        });

        entries.len()
    }
}

impl Default for Namespace {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for Namespace {
    fn eq(&self, other: &Self) -> bool {
        self.inner.id == other.inner.id
    }
}

impl Eq for Namespace {}

impl Hash for Namespace {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.inner.id.hash(state);
    }
}

impl fmt::Debug for Namespace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Namespace").field(&self.inner.id.0).finish()
    }
}

impl From<&Namespace> for Namespace {
    fn from(namespace: &Namespace) -> Self {
        namespace.clone()
    }
}

/// Which geometric properties a matched-geometry transition synchronizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatchedGeometryProperties {
    /// Matches both position and size.
    #[default]
    Frame,
    /// Matches only position, preserving the destination view's own size.
    Position,
    /// Matches only size, preserving the destination view's own position.
    Size,
}

impl MatchedGeometryProperties {
    /// Whether position is matched.
    pub fn matches_position(self) -> bool {
        matches!(self, Self::Frame | Self::Position)
    }

    /// Whether size is matched.
    pub fn matches_size(self) -> bool {
        matches!(self, Self::Frame | Self::Size)
    }
}

/// Configuration for [`MatchedGeometryExt::matched_geometry_with`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchedGeometryOptions {
    /// Which geometry properties are matched (default [`MatchedGeometryProperties::Frame`]).
    pub properties: MatchedGeometryProperties,
    /// Reference point within the frame used when aligning mismatched sizes (default
    /// [`UnitPoint::CENTER`]).
    pub anchor: UnitPoint,
    /// Whether this view acts as a geometry source (`true`, default) or follows an active source
    /// (`false`).
    pub is_source: bool,
}

impl Default for MatchedGeometryOptions {
    fn default() -> Self {
        Self {
            properties: MatchedGeometryProperties::Frame,
            anchor: UnitPoint::CENTER,
            is_source: true,
        }
    }
}

#[crate::dot_helpers]
impl MatchedGeometryOptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets which geometric properties are matched (`.frame`, `.position`, or `.size` in `elg!`).
    pub fn properties(mut self, properties: impl Into<MatchedGeometryProperties>) -> Self {
        self.properties = properties.into();

        self
    }

    /// Sets the anchor point used when aligning frames of different sizes.
    pub fn anchor(mut self, anchor: impl Into<UnitPoint>) -> Self {
        self.anchor = anchor.into();

        self
    }

    /// Sets whether this view provides source geometry (`true`) or follows an active source
    /// (`false`).
    pub fn is_source(mut self, is_source: bool) -> Self {
        self.is_source = is_source;

        self
    }
}

struct MatchedGeometryElement {
    element: Option<ElementId>,
    namespace: Namespace,
    key: ItemKey,
    properties: MatchedGeometryProperties,
    anchor: UnitPoint,
    is_source: bool,
    placed_once: bool,
    mounted_update: u64,
    had_handoff: bool,
    key_changed: bool,
    /// Source size that was used during the latest `measure` call (for size-matching followers).
    measured_source_size: Option<Size>,
}

impl Drop for MatchedGeometryElement {
    fn drop(&mut self) {
        if let Some(element) = self.element {
            self.namespace.remove_member(&self.key, element);
        }
    }
}

impl MatchedGeometryElement {
    fn content(layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }

    fn arrange_source(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        content: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        layout.place(content, Point::new(bounds.x, bounds.y), proposal);

        let shift = layout.drawn_shift(id);
        let target_window = bounds.translated(shift.x, shift.y);
        let first_place = !self.placed_once;

        self.placed_once = true;

        if first_place && let Some(departed) = self.namespace.fresh_departed(&self.key, id) {
            let animation = layout_animation()
                .or_else(|| layout.implicit_animation(id))
                .or(departed.animation.clone())
                .filter(|_| layout.animates_layout(id));

            if let Some(animation) = animation {
                let from_local = departed.drawn_window.translated(-shift.x, -shift.y);
                let start_local = matched_rect(from_local, bounds, self.properties, self.anchor);

                if start_local != bounds && rect_is_finite(start_local) && rect_is_finite(bounds) {
                    layout.seed_matched_animation(id, start_local, bounds, animation.as_ref());
                    self.had_handoff = true;
                }

                // If the departing element is still exiting in the tree (e.g. under `If` or
                // `ForEach`), glide it toward this arriving target so both cross-dissolve in place.
                if !departed.exiting_animated && layout.contains(departed.element) {
                    let dep_shift = layout.drawn_shift(departed.element);
                    let dep_current = layout.frame_of(departed.element);
                    let dep_dest = target_window.translated(-dep_shift.x, -dep_shift.y);
                    let dep_target =
                        matched_rect(dep_dest, dep_current, departed.properties, departed.anchor);

                    if dep_target != dep_current
                        && rect_is_finite(dep_current)
                        && rect_is_finite(dep_target)
                    {
                        layout.animate_subtree_between(
                            departed.element,
                            dep_current,
                            dep_target,
                            animation.as_ref(),
                        );
                    }

                    self.namespace
                        .mark_departed_exiting_animated(&self.key, departed.element);
                }
            }
        }

        let followers_to_sync = self.namespace.record_source(&self.key, id, target_window);

        for follower in followers_to_sync {
            if follower != id && layout.contains(follower) {
                layout.request_sync(follower);
            }
        }
    }

    fn arrange_follower(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        content: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        let source_window = self.namespace.source_window(&self.key, id);

        self.namespace.record_follower(&self.key, id, source_window);

        let Some(source_window) = source_window else {
            layout.place(content, Point::new(bounds.x, bounds.y), proposal);
            return;
        };

        // If size matching is enabled and `measure` ran before the source's current size was known,
        // request a settle pass so enclosing containers re-measure with the matched size.
        if self.properties.matches_size() && self.measured_source_size != Some(source_window.size())
        {
            layout.request_sync(id);
        }

        let shift = layout.drawn_shift(id);
        let source_local = source_window.translated(-shift.x, -shift.y);
        let child_proposal = if self.properties.matches_size() {
            ProposedSize {
                width: Some(source_local.width.max(0.0)),
                height: Some(source_local.height.max(0.0)),
            }
        } else {
            proposal
        };
        let child_size = layout.size_that_fits(content, child_proposal);
        let target_pos = match self.properties {
            MatchedGeometryProperties::Frame | MatchedGeometryProperties::Position => {
                aligned_by_anchor(source_local, child_size, self.anchor)
            }
            MatchedGeometryProperties::Size => aligned_by_anchor(bounds, child_size, self.anchor),
        };

        let first_place = !self.placed_once;
        let settling_initial_mount =
            !self.had_handoff && !self.key_changed && self.mounted_update == current_update();

        self.placed_once = true;

        if first_place && let Some(departed) = self.namespace.fresh_departed(&self.key, id) {
            let animation = layout_animation()
                .or_else(|| layout.implicit_animation(id))
                .or(departed.animation)
                .filter(|_| layout.animates_layout(id));

            layout.place_snapping(content, target_pos, child_proposal);

            if let Some(animation) = animation {
                let child_target = Rect::new(
                    target_pos.x,
                    target_pos.y,
                    child_size.width,
                    child_size.height,
                );
                let from_local = departed.drawn_window.translated(-shift.x, -shift.y);
                let start_local =
                    matched_rect(from_local, child_target, self.properties, self.anchor);

                if start_local != child_target
                    && rect_is_finite(start_local)
                    && rect_is_finite(child_target)
                {
                    layout.seed_matched_animation(
                        content,
                        start_local,
                        child_target,
                        animation.as_ref(),
                    );
                    self.had_handoff = true;
                }
            }

            return;
        }

        if settling_initial_mount {
            layout.place_snapping(content, target_pos, child_proposal);
        } else {
            layout.place(content, target_pos, child_proposal);
        }
    }
}

impl ElementKind for MatchedGeometryElement {
    fn name(&self) -> &'static str {
        "MatchedGeometry"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.property("id", format!("{:?}", self.key));
        out.property("role", if self.is_source { "source" } else { "follower" });
        out.property("properties", format!("{:?}", self.properties));
    }

    fn wrapped_child(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        Self::content(layout, id)
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let Some(content) = Self::content(layout, id) else {
            self.measured_source_size = None;
            return Size::default();
        };

        if !self.is_source
            && self.properties.matches_size()
            && let Some(source_window) = self.namespace.source_window(&self.key, id)
        {
            self.measured_source_size = Some(source_window.size());

            let offer = ProposedSize {
                width: Some(source_window.width.max(0.0)),
                height: Some(source_window.height.max(0.0)),
            };

            return layout.size_that_fits(content, offer);
        }

        self.measured_source_size = None;

        layout.size_that_fits(content, proposal)
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        let Some(content) = Self::content(layout, id) else {
            return;
        };

        if self.is_source {
            self.arrange_source(layout, id, content, bounds, proposal);
        } else {
            self.arrange_follower(layout, id, content, bounds, proposal);
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(content) = Self::content(layout, id) {
            layout.paint(content, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        Self::content(layout, id).is_some_and(|content| layout.hit_test(content, point, path))
    }
}

struct MatchedGeometryShared {
    id: ElementId,
    tree: WeakTreeRef,
    key_prop: RefCell<Prop<ItemKey>>,
    environment: RefCell<EnvironmentValues>,
    namespace: RefCell<Namespace>,
    current_key: RefCell<ItemKey>,
    options: Cell<MatchedGeometryOptions>,
    swapped: Cell<Option<State<u64>>>,
}

impl MatchedGeometryShared {
    fn start_watching(self: &Rc<Self>) {
        let swapped = State::new(0_u64);

        self.swapped.set(Some(swapped));

        let shared = self.clone();

        effect(move || {
            swapped.get();

            let key = {
                let prop = shared.key_prop.borrow().clone();
                let env = shared.environment.borrow().clone();

                prop.get(&env)
            };

            untrack(|| shared.apply_key(key));
        });
    }

    fn apply_key(&self, new_key: ItemKey) {
        let old_key = {
            let current = self.current_key.borrow();

            if *current == new_key {
                return;
            }

            current.clone()
        };

        *self.current_key.borrow_mut() = new_key.clone();

        let namespace = self.namespace.borrow().clone();
        let options = self.options.get();

        let Some(tree) = self.tree.upgrade() else {
            namespace.remove_member(&old_key, self.id);
            return;
        };

        if options.is_source {
            let drawn_window = tree.drawn_frame(self.id);
            let animation = current_animation().or_else(|| tree.implicit_animation_of(self.id));
            let followers = namespace.depart_source(
                &old_key,
                self.id,
                drawn_window,
                options.properties,
                options.anchor,
                animation,
            );

            for follower in followers {
                if follower != self.id && tree.contains(follower) {
                    tree.invalidate_layout(follower);
                }
            }
        } else {
            namespace.remove_follower(&old_key, self.id);
        }

        tree.update_kind::<MatchedGeometryElement>(self.id, |element| {
            element.key = new_key;
            element.key_changed = true;

            Change::Layout
        });
    }

    fn depart(&self) {
        let namespace = self.namespace.borrow().clone();
        let key = self.current_key.borrow().clone();
        let options = self.options.get();

        let Some(tree) = self.tree.upgrade() else {
            namespace.remove_member(&key, self.id);
            return;
        };

        let target_el = if options.is_source {
            self.id
        } else {
            tree.children(self.id).first().copied().unwrap_or(self.id)
        };
        let drawn_window = tree.drawn_frame(target_el);
        let animation = current_animation().or_else(|| tree.implicit_animation_of(self.id));

        let followers = if options.is_source {
            namespace.depart_source(
                &key,
                self.id,
                drawn_window,
                options.properties,
                options.anchor,
                animation,
            )
        } else {
            namespace.remove_follower(&key, self.id);
            Vec::new()
        };

        for follower in followers {
            if follower != self.id && tree.contains(follower) {
                tree.invalidate_layout(follower);
            }
        }
    }
}

struct MatchedGeometryNode {
    content: View,
    id: Prop<ItemKey>,
    namespace: Namespace,
    options: MatchedGeometryOptions,
}

impl ViewNode for MatchedGeometryNode {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<MatchedGeometryNode>())
            .is_some_and(|other| {
                self.id == other.id
                    && self.namespace == other.namespace
                    && self.options == other.options
                    && self.content.same_as(&other.content)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let initial_key = untrack(|| self.id.get(context.environment()));
        let element = context.tree().insert(MatchedGeometryElement {
            element: None,
            namespace: self.namespace.clone(),
            key: initial_key.clone(),
            properties: self.options.properties,
            anchor: self.options.anchor,
            is_source: self.options.is_source,
            placed_once: false,
            mounted_update: current_update(),
            had_handoff: false,
            key_changed: false,
            measured_source_size: None,
        });

        context
            .tree()
            .with_kind_mut::<MatchedGeometryElement, _>(element, |kind| {
                kind.element = Some(element);
            });

        watch_owned_children(context, element);

        let content = self.content.lower_owned(context);

        context.tree().attach(element, content);

        let sync_tree = context.tree().downgrade();

        context.tree().register_sync(
            element,
            Rc::new(move || {
                if let Some(tree) = sync_tree.upgrade() {
                    tree.invalidate_layout(element);
                }
            }),
        );

        let shared = Rc::new(MatchedGeometryShared {
            id: element,
            tree: context.tree().downgrade(),
            key_prop: RefCell::new(self.id.clone()),
            environment: RefCell::new(context.environment().clone()),
            namespace: RefCell::new(self.namespace.clone()),
            current_key: RefCell::new(initial_key),
            options: Cell::new(self.options),
            swapped: Cell::new(None),
        });

        context
            .tree()
            .keep_binding(element, "matched_geometry", shared.clone());

        if self.id.is_reactive() && has_scope() {
            shared.start_watching();
        }

        if has_scope() {
            let end_shared = shared.clone();

            on_scope_end(move || end_shared.depart());
        }

        element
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
            .and_then(|old| old.downcast_ref::<MatchedGeometryNode>())
        else {
            return false;
        };
        let Some(shared) = context
            .tree()
            .binding(id, "matched_geometry")
            .and_then(|entry| entry.downcast::<MatchedGeometryShared>().ok())
        else {
            return false;
        };

        let old_ns = shared.namespace.borrow().clone();
        let old_key = shared.current_key.borrow().clone();
        let old_options = shared.options.get();
        let ns_changed = old_ns != self.namespace;
        let options_changed = old_options != self.options;

        if ns_changed || old_options.is_source != self.options.is_source {
            if old_options.is_source {
                let drawn_window = context.tree().drawn_frame(id);
                let animation =
                    current_animation().or_else(|| context.tree().implicit_animation_of(id));
                let followers = old_ns.depart_source(
                    &old_key,
                    id,
                    drawn_window,
                    old_options.properties,
                    old_options.anchor,
                    animation,
                );

                for follower in followers {
                    if follower != id && context.tree().contains(follower) {
                        context.tree().invalidate_layout(follower);
                    }
                }
            } else {
                old_ns.remove_follower(&old_key, id);
            }
        }

        *shared.namespace.borrow_mut() = self.namespace.clone();
        *shared.environment.borrow_mut() = context.environment().clone();
        shared.options.set(self.options);

        if ns_changed || options_changed {
            let new_namespace = self.namespace.clone();
            let new_options = self.options;

            context
                .tree()
                .update_kind::<MatchedGeometryElement>(id, |element| {
                    element.namespace = new_namespace;
                    element.properties = new_options.properties;
                    element.anchor = new_options.anchor;
                    element.is_source = new_options.is_source;
                    element.measured_source_size = None;

                    Change::Layout
                });
        }

        let prop_changed = *shared.key_prop.borrow() != self.id;

        if prop_changed || self.id.needs_environment() {
            *shared.key_prop.borrow_mut() = self.id.clone();

            match shared.swapped.get() {
                Some(swapped) => swapped.set(swapped.peek() + 1),
                None => match self.id.static_value() {
                    Some(value) => shared.apply_key(value.clone()),
                    None if has_scope() => shared.start_watching(),
                    None => {
                        let next = untrack(|| self.id.get(context.environment()));

                        shared.apply_key(next);
                    }
                },
            }
        }

        update_only_child(&self.content, &old.content, id, context)
    }
}

/// Shared-element / matched-geometry transitions across view branches and containers.
#[crate::dot_helpers]
pub trait MatchedGeometryExt: IntoView + Sized {
    /// Matches this view's geometry with other views sharing `id` in `namespace` using the default
    /// options ([`MatchedGeometryProperties::Frame`], [`UnitPoint::CENTER`], `is_source: true`).
    fn matched_geometry(self, id: impl IntoProp<ItemKey>, namespace: impl Into<Namespace>) -> View {
        self.matched_geometry_with(id, namespace, |options| options)
    }

    /// Matches this view's geometry with customized [`MatchedGeometryOptions`].
    fn matched_geometry_with(
        self,
        id: impl IntoProp<ItemKey>,
        namespace: impl Into<Namespace>,
        options: impl FnOnce(MatchedGeometryOptions) -> MatchedGeometryOptions,
    ) -> View {
        View::new(MatchedGeometryNode {
            content: self.into_view(),
            id: id.into_prop(),
            namespace: namespace.into(),
            options: options(MatchedGeometryOptions::default()),
        })
    }
}

impl<V: IntoView> MatchedGeometryExt for V {}

fn is_fresh(departed: &DepartedRecord) -> bool {
    departed.update == current_update() && departed.frame_time == frame_time()
}

fn rect_is_finite(rect: Rect) -> bool {
    [rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|v| v.is_finite())
}

/// Positions a box of `size` so its `anchor` point aligns with `reference`'s `anchor` point.
fn aligned_by_anchor(reference: Rect, size: Size, anchor: UnitPoint) -> Point {
    let ax = if anchor.x.is_finite() { anchor.x } else { 0.5 };
    let ay = if anchor.y.is_finite() { anchor.y } else { 0.5 };

    Point::new(
        reference.x + (reference.width - size.width) * ax,
        reference.y + (reference.height - size.height) * ay,
    )
}

/// Builds a rectangle taking the selected `properties` from `from` and the rest from `target`,
/// aligned around `anchor`.
fn matched_rect(
    from: Rect,
    target: Rect,
    properties: MatchedGeometryProperties,
    anchor: UnitPoint,
) -> Rect {
    match properties {
        MatchedGeometryProperties::Frame => from,
        MatchedGeometryProperties::Position => {
            let origin = aligned_by_anchor(from, target.size(), anchor);

            Rect::new(origin.x, origin.y, target.width, target.height)
        }
        MatchedGeometryProperties::Size => {
            let origin = aligned_by_anchor(target, from.size(), anchor);

            Rect::new(origin.x, origin.y, from.width, from.height)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment::EnvironmentValues;
    use crate::graphics::shapes::{Rectangle, ShapeExt};
    use crate::layout::modifiers::ViewExt;
    use crate::tree::TreeRef;
    use crate::view::Mount;
    use elg_animation::set_frame_time;
    use elg_paint::Color;

    #[test]
    fn namespace_cleans_up_entries_after_unmount_and_update_end() {
        set_frame_time(10.0);

        let ns = Namespace::new();
        let tree = TreeRef::new();
        let view = Rectangle
            .fill(Color::BLACK)
            .frame(40.0, 20.0)
            .matched_geometry("item", &ns);
        let mount = Mount::new(&tree, &view, EnvironmentValues::new());
        let proposal = ProposedSize {
            width: Some(100.0),
            height: Some(100.0),
        };

        tree.place_settled(mount.root(), Point::default(), proposal);
        assert_eq!(ns.active_entry_count(), 1);

        drop(mount);
        elg_reactive::end_update();

        assert_eq!(ns.active_entry_count(), 0);

        set_frame_time(0.0);
    }
}

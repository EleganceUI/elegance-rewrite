//! Logical geometry observation, named coordinate spaces, and reactive geometry reading.

use crate::events::callback;
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::tree::{ElementId, ElementKind, TreeRef};
use crate::view::update::UpdateOutcome;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::{AppCode, run_app_code};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_reactive::{State, untrack, without_scope};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A coordinate space in which a view's logical geometry can be expressed, in points.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum CoordinateSpace {
    /// The view's own bounds, with origin `(0, 0)`.
    #[default]
    Local,
    /// The window's logical coordinate space, after scroll and effect offsets.
    Window,
    /// The coordinate space of the nearest ancestor (or self) tagged with `.coordinate_space(name)`.
    /// Falls back to [`Window`](Self::Window) if no ancestor carries that name.
    Named(Cow<'static, str>),
}

impl CoordinateSpace {
    /// A named coordinate space.
    pub fn named(name: impl Into<Cow<'static, str>>) -> Self {
        Self::Named(name.into())
    }
}

impl From<&'static str> for CoordinateSpace {
    fn from(name: &'static str) -> Self {
        Self::Named(Cow::Borrowed(name))
    }
}

impl From<String> for CoordinateSpace {
    fn from(name: String) -> Self {
        Self::Named(Cow::Owned(name))
    }
}

impl From<Cow<'static, str>> for CoordinateSpace {
    fn from(name: Cow<'static, str>) -> Self {
        Self::Named(name)
    }
}

/// Logical geometry captured for one element: its size, its drawn frame in window points, and its
/// origin in every named ancestor coordinate space above it (nearest first).
#[derive(Clone, PartialEq, Default)]
pub(crate) struct GeometrySnapshot {
    pub(crate) size: Size,
    pub(crate) window_frame: Rect,
    pub(crate) spaces: Rc<[(Cow<'static, str>, Point)]>,
}

impl GeometrySnapshot {
    pub(crate) fn frame(&self, space: &CoordinateSpace) -> Rect {
        match space {
            CoordinateSpace::Local => Rect::new(0.0, 0.0, self.size.width, self.size.height),
            CoordinateSpace::Window => self.window_frame,
            CoordinateSpace::Named(name) => self
                .spaces
                .iter()
                .find(|(space_name, _)| space_name == name)
                .map_or(self.window_frame, |(_, origin)| {
                    Rect::new(origin.x, origin.y, self.size.width, self.size.height)
                }),
        }
    }
}

/// Reactive logical geometry handle for a view, given to [`GeometryReader`] and
/// [`GeometryExt::on_geometry_change_of`].
///
/// `GeometryProxy` is `Copy` and lives as long as its owning view is mounted. Reading [`size`](Self::size)
/// or [`frame`](Self::frame) inside a reactive closure tracks geometry changes across resizes,
/// layout moves, and scroll offsets.
#[derive(Clone, Copy)]
pub struct GeometryProxy {
    state: State<GeometrySnapshot>,
}

#[crate::dot_helpers]
impl GeometryProxy {
    pub(crate) fn new(state: State<GeometrySnapshot>) -> Self {
        Self { state }
    }

    /// The logical size of the view, in points.
    pub fn size(self) -> Size {
        if self.state.is_alive() {
            self.state.with(|snapshot| snapshot.size)
        } else {
            Size::default()
        }
    }

    /// The logical rectangle of the view, in points, expressed in `space`.
    pub fn frame(self, space: impl Into<CoordinateSpace>) -> Rect {
        let space = space.into();

        if self.state.is_alive() {
            self.state.with(|snapshot| snapshot.frame(&space))
        } else {
            Rect::default()
        }
    }
}

/// One named coordinate space attached to an element.
pub(crate) struct CoordinateSpaceEntry {
    pub(crate) name: RefCell<Cow<'static, str>>,
}

struct CoordinateSpaceNode {
    content: View,
    name: Cow<'static, str>,
}

impl ViewNode for CoordinateSpaceNode {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<CoordinateSpaceNode>())
            .is_some_and(|other| self.name == other.name && self.content.same_as(&other.content))
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = self.content.lower(context);
        let entry = Rc::new(CoordinateSpaceEntry {
            name: RefCell::new(self.name.clone()),
        });

        context.tree().register_coordinate_space(id, entry.clone());
        context.tree().add_component(id, entry);

        id
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> UpdateOutcome {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<CoordinateSpaceNode>())
        else {
            return UpdateOutcome::Failed;
        };

        let Some(entry) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<CoordinateSpaceEntry>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        match self
            .content
            .update_outcome(&old.content, id, depth + 1, context)
        {
            UpdateOutcome::Updated => {
                *entry.name.borrow_mut() = self.name.clone();

                UpdateOutcome::Updated
            }
            UpdateOutcome::Replaced(made) => {
                *entry.name.borrow_mut() = self.name.clone();
                context.tree().move_coordinate_space(id, made, &entry);
                context.tree().add_component(made, entry);

                UpdateOutcome::Replaced(made)
            }
            UpdateOutcome::Failed => UpdateOutcome::Failed,
        }
    }
}

/// What one mount of a geometry observer remembers.
pub(crate) struct GeometryObserver {
    kind: ObserverKind,
}

type DerivedEvaluate = Box<dyn Fn(GeometryProxy) -> Option<Box<dyn FnOnce()>>>;

enum ObserverKind {
    Rect {
        space: RefCell<CoordinateSpace>,
        action: RefCell<Rc<dyn Fn(Rect)>>,
        last: Cell<Option<Rect>>,
    },
    Derived {
        state: State<GeometrySnapshot>,
        evaluate: DerivedEvaluate,
    },
    Reader {
        state: State<GeometrySnapshot>,
    },
}

impl Drop for GeometryObserver {
    fn drop(&mut self) {
        if let ObserverKind::Derived { state, .. } = &self.kind {
            state.dispose();
        }
    }
}

impl GeometryObserver {
    /// Checks `snapshot` against the last reported value and returns the app callback to run
    /// outside any tree borrow, if the observed value changed.
    pub(crate) fn check(&self, snapshot: GeometrySnapshot) -> Option<Box<dyn FnOnce()>> {
        match &self.kind {
            ObserverKind::Rect {
                space,
                action,
                last,
            } => {
                let rect = snapshot.frame(&space.borrow());

                if last.get().is_some_and(|prev| rects_equal(prev, rect)) {
                    return None;
                }

                last.set(Some(rect));
                let action = action.borrow().clone();

                Some(Box::new(move || action(rect)))
            }
            ObserverKind::Derived { state, evaluate } => {
                let state = *state;
                let proxy = GeometryProxy::new(state);

                if !state.is_alive() {
                    return None;
                }

                state.set(snapshot);

                let mut task = None;

                run_app_code(AppCode::Layout, || {
                    task = untrack(|| evaluate(proxy));
                });

                task
            }
            ObserverKind::Reader { state } => {
                let state = *state;

                if !state.is_alive() {
                    return None;
                }

                let changed = state.peek_with(|current| *current != snapshot);

                if changed {
                    Some(Box::new(move || {
                        if state.is_alive() {
                            state.set(snapshot);
                        }
                    }))
                } else {
                    None
                }
            }
        }
    }
}

fn rects_equal(a: Rect, b: Rect) -> bool {
    a.x.to_bits() == b.x.to_bits()
        && a.y.to_bits() == b.y.to_bits()
        && a.width.to_bits() == b.width.to_bits()
        && a.height.to_bits() == b.height.to_bits()
}

struct RectGeometryObserved {
    content: View,
    space: CoordinateSpace,
    action: Rc<dyn Fn(Rect)>,
}

impl ViewNode for RectGeometryObserved {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = self.content.lower(context);
        let observer = Rc::new(GeometryObserver {
            kind: ObserverKind::Rect {
                space: RefCell::new(self.space.clone()),
                action: RefCell::new(self.action.clone()),
                last: Cell::new(None),
            },
        });

        context
            .tree()
            .register_geometry_observer(id, observer.clone());
        context.tree().add_component(id, observer);

        id
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> UpdateOutcome {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<RectGeometryObserved>())
        else {
            return UpdateOutcome::Failed;
        };

        let Some(observer) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<GeometryObserver>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        let apply_swap = |observer: &GeometryObserver| {
            if let ObserverKind::Rect {
                space,
                action,
                last,
            } = &observer.kind
            {
                let mut current_space = space.borrow_mut();

                if *current_space != self.space {
                    *current_space = self.space.clone();
                    last.set(None);
                }

                *action.borrow_mut() = self.action.clone();
            }
        };

        match self
            .content
            .update_outcome(&old.content, id, depth + 1, context)
        {
            UpdateOutcome::Updated => {
                apply_swap(&observer);

                UpdateOutcome::Updated
            }
            UpdateOutcome::Replaced(made) => {
                apply_swap(&observer);
                context.tree().move_geometry_observer(id, made, &observer);
                context.tree().add_component(made, observer);

                UpdateOutcome::Replaced(made)
            }
            UpdateOutcome::Failed => UpdateOutcome::Failed,
        }
    }
}

struct DerivedGeometryObserved<T: Clone + PartialEq + 'static> {
    content: View,
    select: Rc<dyn Fn(GeometryProxy) -> T>,
    action: Rc<dyn Fn(T)>,
}

struct DerivedSlots<T: Clone + PartialEq + 'static> {
    select: RefCell<Rc<dyn Fn(GeometryProxy) -> T>>,
    action: RefCell<Rc<dyn Fn(T)>>,
}

struct DerivedHandle<T: Clone + PartialEq + 'static> {
    observer: Rc<GeometryObserver>,
    slots: Rc<DerivedSlots<T>>,
}

impl<T: Clone + PartialEq + 'static> ViewNode for DerivedGeometryObserved<T> {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = self.content.lower(context);
        let state = without_scope(|| State::new(GeometrySnapshot::default()));
        let slots = Rc::new(DerivedSlots {
            select: RefCell::new(self.select.clone()),
            action: RefCell::new(self.action.clone()),
        });
        let slots_in = slots.clone();
        let last: RefCell<Option<T>> = RefCell::new(None);
        let observer = Rc::new(GeometryObserver {
            kind: ObserverKind::Derived {
                state,
                evaluate: Box::new(move |proxy| {
                    let select = slots_in.select.borrow().clone();
                    let next = select(proxy);
                    let mut prev = last.borrow_mut();

                    if prev.as_ref() == Some(&next) {
                        return None;
                    }

                    *prev = Some(next.clone());
                    let action = slots_in.action.borrow().clone();

                    Some(Box::new(move || action(next)))
                }),
            },
        });
        let handle = Rc::new(DerivedHandle {
            observer: observer.clone(),
            slots,
        });

        context.tree().register_geometry_observer(id, observer);
        context.tree().add_component(id, handle);

        id
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> UpdateOutcome {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<DerivedGeometryObserved<T>>())
        else {
            return UpdateOutcome::Failed;
        };

        let Some(handle) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<DerivedHandle<T>>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        match self
            .content
            .update_outcome(&old.content, id, depth + 1, context)
        {
            UpdateOutcome::Updated => {
                *handle.slots.select.borrow_mut() = self.select.clone();
                *handle.slots.action.borrow_mut() = self.action.clone();

                UpdateOutcome::Updated
            }
            UpdateOutcome::Replaced(made) => {
                *handle.slots.select.borrow_mut() = self.select.clone();
                *handle.slots.action.borrow_mut() = self.action.clone();
                context
                    .tree()
                    .move_geometry_observer(id, made, &handle.observer);
                context.tree().add_component(made, handle);

                UpdateOutcome::Replaced(made)
            }
            UpdateOutcome::Failed => UpdateOutcome::Failed,
        }
    }
}

/// The modifiers that name coordinate spaces and observe logical geometry.
#[crate::dot_helpers]
pub trait GeometryExt: IntoView + Sized {
    /// Names the coordinate space of this view so descendants can query or observe frames relative
    /// to its top-left corner via [`CoordinateSpace::named`] or `.on_geometry_change("name", ...)`.
    fn coordinate_space(self, name: impl Into<Cow<'static, str>>) -> View {
        View::new(CoordinateSpaceNode {
            content: self.into_view(),
            name: name.into(),
        })
    }

    /// Calls `action` with the logical [`Rect`] of this view in `space` (in points) once placed,
    /// and again whenever its logical size or position in `space` changes across resizes, layout
    /// moves, or scroll offsets.
    fn on_geometry_change(
        self,
        space: impl Into<CoordinateSpace>,
        action: impl FnMut(Rect) + 'static,
    ) -> View {
        View::new(RectGeometryObserved {
            content: self.into_view(),
            space: space.into(),
            action: callback::action_of(action),
        })
    }

    /// Evaluates `select` against this view's logical [`GeometryProxy`] after layout and paint,
    /// calling `action` only when the returned value changes.
    fn on_geometry_change_of<T: Clone + PartialEq + 'static>(
        self,
        select: impl Fn(GeometryProxy) -> T + 'static,
        action: impl FnMut(T) + 'static,
    ) -> View {
        View::new(DerivedGeometryObserved {
            content: self.into_view(),
            select: Rc::new(select),
            action: callback::action_of(action),
        })
    }
}

impl<V: IntoView> GeometryExt for V {}

/// A container that reads its own offered logical geometry and exposes it reactively to its
/// content via a [`GeometryProxy`].
///
/// The content closure runs once when mounted; reactive properties inside it that read
/// `geo.size()` or `geo.frame(...)` update in place across resizes, layout moves, and scroll
/// offsets without remounting child state.
pub struct GeometryReader {
    content: Rc<dyn Fn(GeometryProxy) -> View>,
}

impl GeometryReader {
    /// Creates a geometry reader whose `content` builds a child view using the reader's reactive
    /// [`GeometryProxy`].
    pub fn new<V: IntoView>(content: impl Fn(GeometryProxy) -> V + 'static) -> Self {
        Self {
            content: Rc::new(move |proxy| content(proxy).into_view()),
        }
    }
}

impl IntoView for GeometryReader {
    fn into_view(self) -> View {
        View::new(self)
    }
}

struct GeometryReaderElement {
    state: State<GeometrySnapshot>,
    last_bounds: Option<Rect>,
}

impl Drop for GeometryReaderElement {
    fn drop(&mut self) {
        self.state.dispose();
    }
}

impl GeometryReaderElement {
    fn child(layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }
}

impl ElementKind for GeometryReaderElement {
    fn name(&self) -> &'static str {
        "GeometryReader"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        if self.state.is_alive() {
            let size = self.state.peek_with(|s| s.size);

            out.property("size", format!("{:.0} x {:.0}", size.width, size.height));
        }
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let needs_fallback =
            proposal.width.is_none_or(f32::is_nan) || proposal.height.is_none_or(f32::is_nan);
        let fallback = if needs_fallback {
            Self::child(layout, id).map_or(Size::new(10.0, 10.0), |child| {
                let ideal = layout.size_that_fits(child, ProposedSize::unspecified());

                Size::new(
                    if ideal.width.is_finite() {
                        ideal.width
                    } else {
                        10.0
                    },
                    if ideal.height.is_finite() {
                        ideal.height
                    } else {
                        10.0
                    },
                )
            })
        } else {
            Size::default()
        };

        let width = match proposal.width {
            Some(w) if !w.is_nan() => w.max(0.0),
            _ => fallback.width,
        };
        let height = match proposal.height {
            Some(h) if !h.is_nan() => h.max(0.0),
            _ => fallback.height,
        };

        Size::new(width, height)
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        _proposal: ProposedSize,
    ) {
        if self.last_bounds != Some(bounds) {
            self.last_bounds = Some(bounds);
            layout.request_sync(id);
        }

        if let Some(child) = Self::child(layout, id) {
            let offer = ProposedSize {
                width: Some(bounds.width),
                height: Some(bounds.height),
            };

            layout.place(child, Point::new(bounds.x, bounds.y), offer);
        }
    }

    fn wrapped_child(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        Self::child(layout, id)
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(child) = Self::child(layout, id) {
            layout.paint(child, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        Self::child(layout, id).is_some_and(|child| layout.hit_test(child, point, path))
    }
}

impl ViewNode for GeometryReader {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let state = without_scope(|| State::new(GeometrySnapshot::default()));
        let proxy = GeometryProxy::new(state);
        let id = context.tree().insert(GeometryReaderElement {
            state,
            last_bounds: None,
        });

        let weak_tree = context.tree().downgrade();

        context.tree().register_sync(
            id,
            Rc::new(move || {
                if !state.is_alive() {
                    return;
                }

                let Some(tree) = weak_tree.upgrade() else {
                    return;
                };

                if let Some(snapshot) = tree.geometry_snapshot(id) {
                    let changed = state.peek_with(|current| *current != snapshot);

                    if changed {
                        state.set(snapshot);
                    }
                }
            }),
        );

        context.tree().register_geometry_observer(
            id,
            Rc::new(GeometryObserver {
                kind: ObserverKind::Reader { state },
            }),
        );

        crate::view::update::watch_owned_children(context, id);

        let mut built = View::empty();

        run_app_code(AppCode::Body, || {
            built = (self.content)(proxy);
        });

        let child = built.lower_owned(context);

        context.tree().attach(id, child);

        id
    }
}

impl TreeRef {
    /// Captures the logical geometry snapshot of `id` in window coordinates and every named
    /// ancestor coordinate space above it (nearest first). Returns `None` if `id` is gone or has
    /// not been placed.
    pub(crate) fn geometry_snapshot(&self, id: ElementId) -> Option<GeometrySnapshot> {
        let tree = self.borrow();
        let content = tree.get(id)?;

        if !content.layout.placed {
            return None;
        }

        let own_frame = content.layout.shown.current();
        let own_origin = Point::new(own_frame.x, own_frame.y);
        let size = own_frame.size();
        let has_spaces = !tree.coordinate_spaces.is_empty();
        let mut spaces: Vec<(Cow<'static, str>, Point)> = Vec::new();

        // Accumulate content_offset() of strict ancestors as we walk upward from `id`.
        // For any ancestor `a`, the relative position of `id` inside `a` is:
        //   (own_origin + sum_offsets_between_id_and_a_inclusive_of_a) - a.shown.origin
        // because offsets above `a` cancel out completely.
        let mut shift = Point::default();

        if has_spaces && let Some(entries) = tree.coordinate_spaces.get(&id) {
            for entry in entries {
                let name = entry.name.borrow().clone();

                if !spaces.iter().any(|(existing, _)| *existing == name) {
                    spaces.push((name, Point::default()));
                }
            }
        }

        let mut above = content.parent;

        while let Some(ancestor) = above {
            let Some(ancestor_content) = tree.get(ancestor) else {
                break;
            };

            if let Some(kind) = &ancestor_content.kind {
                let offset = kind.content_offset();

                shift = Point::new(shift.x + offset.x, shift.y + offset.y);
            }

            if has_spaces
                && ancestor_content.layout.placed
                && let Some(entries) = tree.coordinate_spaces.get(&ancestor)
            {
                let ancestor_frame = ancestor_content.layout.shown.current();
                let relative = Point::new(
                    own_origin.x + shift.x - ancestor_frame.x,
                    own_origin.y + shift.y - ancestor_frame.y,
                );

                for entry in entries {
                    let name = entry.name.borrow().clone();

                    if !spaces.iter().any(|(existing, _)| *existing == name) {
                        spaces.push((name, relative));
                    }
                }
            }

            above = ancestor_content.parent;
        }

        let window_frame = Rect::new(
            own_origin.x + shift.x,
            own_origin.y + shift.y,
            size.width,
            size.height,
        );

        Some(GeometrySnapshot {
            size,
            window_frame,
            spaces: Rc::from(spaces),
        })
    }

    /// Notifies logical geometry observers whose observed geometry changed since the last
    /// notification. Called automatically after layout settles and after paint.
    pub fn notify_geometry(&self) {
        self.notify_geometry_changed();
    }

    pub(crate) fn notify_geometry_changed(&self) -> bool {
        let observers: Vec<(ElementId, Rc<GeometryObserver>)> = {
            let tree = self.borrow();

            if tree.geometry_observers.is_empty() {
                return false;
            }

            tree.geometry_observers
                .iter()
                .flat_map(|(id, list)| list.iter().map(move |observer| (*id, observer.clone())))
                .collect()
        };

        let mut told = Vec::new();

        for (id, observer) in observers {
            if let Some(snapshot) = self.geometry_snapshot(id)
                && let Some(tell) = observer.check(snapshot)
            {
                told.push(tell);
            }
        }

        let fired = !told.is_empty();

        for tell in told {
            run_app_code(AppCode::Layout, tell);
        }

        fired
    }

    pub(crate) fn register_coordinate_space(&self, id: ElementId, entry: Rc<CoordinateSpaceEntry>) {
        self.borrow_mut()
            .coordinate_spaces
            .entry(id)
            .or_default()
            .push(entry);
    }

    pub(crate) fn move_coordinate_space(
        &self,
        from: ElementId,
        to: ElementId,
        entry: &Rc<CoordinateSpaceEntry>,
    ) {
        let mut tree = self.borrow_mut();

        if let Some(list) = tree.coordinate_spaces.get_mut(&from) {
            list.retain(|item| !Rc::ptr_eq(item, entry));

            if list.is_empty() {
                tree.coordinate_spaces.remove(&from);
            }
        }

        tree.coordinate_spaces
            .entry(to)
            .or_default()
            .push(entry.clone());
    }

    pub(crate) fn register_geometry_observer(&self, id: ElementId, observer: Rc<GeometryObserver>) {
        self.borrow_mut()
            .geometry_observers
            .entry(id)
            .or_default()
            .push(observer);
    }

    pub(crate) fn move_geometry_observer(
        &self,
        from: ElementId,
        to: ElementId,
        observer: &Rc<GeometryObserver>,
    ) {
        let mut tree = self.borrow_mut();

        if let Some(list) = tree.geometry_observers.get_mut(&from) {
            list.retain(|entry| !Rc::ptr_eq(entry, observer));

            if list.is_empty() {
                tree.geometry_observers.remove(&from);
            }
        }

        tree.geometry_observers
            .entry(to)
            .or_default()
            .push(observer.clone());
    }
}

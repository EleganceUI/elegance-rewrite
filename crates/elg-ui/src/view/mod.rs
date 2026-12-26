//! Views, which describe what to mount, and how they are mounted.

pub(crate) mod branch;
pub(crate) mod foreach;
pub(crate) mod lifecycle;
pub(crate) mod transition;
pub(crate) mod update;
pub(crate) mod view_modifier;
pub(crate) mod when;

use crate::controls::row_selection::RowSelection;
use crate::environment::prop::Prop;
use crate::environment::{EnvironmentScope, EnvironmentValues};
use crate::layout::container::container;
use crate::stacks::VStackLayout;
use crate::tree::{Change, ElementId, ElementKind, TreeRef};
use elg_animation::{Animation, current_animation};
use elg_core::{AppCode, run_app_code, throw_usage};
use elg_geometry::Axis;
use elg_reactive::{KeptStates, Scope, effect, has_scope, on_scope_end, untrack};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;

/// What mounting a view needs to know: the tree it goes into and the environment where it is placed.
#[derive(Clone)]
pub struct LowerContext {
    tree: TreeRef,
    environment: EnvironmentValues,
    spacer_axis: Option<Axis>,
    /// The selection of rows that the stack over a `ForEach` here is to take.
    rows: Option<Rc<RowSelection>>,
}

impl LowerContext {
    pub fn new(tree: TreeRef, environment: EnvironmentValues) -> Self {
        Self {
            tree,
            environment,
            spacer_axis: None,
            rows: None,
        }
    }

    /// The selection of rows that is waiting for the stack over a `ForEach` that is to have it.
    pub(crate) fn rows(&self) -> Option<&Rc<RowSelection>> {
        self.rows.as_ref()
    }

    /// The same context, with `rows` waiting to be taken, or with none.
    pub(crate) fn with_rows(&self, rows: Option<Rc<RowSelection>>) -> Self {
        Self {
            rows,
            ..self.clone()
        }
    }

    /// The axis a spacer made here grows along: that of the stack it is directly inside.
    pub fn spacer_axis(&self) -> Option<Axis> {
        self.spacer_axis
    }

    /// The same context for the children of a stack that lays out along `axis`.
    pub fn with_spacer_axis(&self, axis: Option<Axis>) -> Self {
        Self {
            spacer_axis: axis,
            ..self.clone()
        }
    }

    pub fn tree(&self) -> &TreeRef {
        &self.tree
    }

    pub fn environment(&self) -> &EnvironmentValues {
        &self.environment
    }

    /// The same context for content placed in `environment`.
    pub fn with_environment(&self, environment: EnvironmentValues) -> Self {
        Self {
            environment,
            ..self.clone()
        }
    }

    /// Ties a property of the element, which is of kind `K`, to `prop`: `apply` sets it now, and
    /// again whenever the prop is reactive and what it reads changes, and says what that asks for. The prop is read outside the tree's borrow, and
    /// nothing is done for an element that has gone.
    ///
    /// Must be called while a scope is current, which owns the effect.
    pub fn bind<K: ElementKind, T: Clone + 'static>(
        &self,
        id: ElementId,
        prop: Prop<T>,
        apply: impl Fn(&mut K, T) -> Change + 'static,
    ) {
        if let Some(value) = prop.static_value() {
            self.tree
                .update_kind::<K>(id, |kind| apply(kind, value.clone()));

            return;
        }

        let tree = self.tree.downgrade();
        let environment = self.environment.clone();

        effect(move || {
            let value = prop.get(&environment);

            if let Some(tree) = tree.upgrade() {
                tree.update_kind::<K>(id, |kind| apply(kind, value));
            }
        });
    }
}

impl LowerContext {
    /// Like [`bind`](Self::bind), for a property that can glide: `apply` is given the animation
    /// that the change is in, if there is one: that of the `with_animation` the change was made in,
    /// or else that of an implicit `.animation` around the element whose watched value changed in
    /// the same update. The first value is where the element starts and is never animated, so a view
    /// made inside an animation does not slide in from nothing.
    ///
    /// Must be called while a scope is current, which owns the effect.
    pub fn bind_animated<K: ElementKind, T: Clone + 'static>(
        &self,
        id: ElementId,
        prop: Prop<T>,
        apply: impl Fn(&mut K, T, Option<&Animation>) -> Change + 'static,
    ) {
        if let Some(value) = prop.static_value() {
            self.tree
                .update_kind::<K>(id, |kind| apply(kind, value.clone(), None));

            return;
        }

        let tree = self.tree.downgrade();
        let environment = self.environment.clone();
        let first = Cell::new(true);

        effect(move || {
            let value = prop.get(&environment);

            let Some(tree) = tree.upgrade() else {
                return;
            };

            let starting = first.replace(false);
            let animation = current_animation()
                .or_else(|| tree.implicit_animation_of(id))
                .filter(|_| !starting);
            let animation = tree.effective_animation(id, animation);

            tree.update_kind::<K>(id, |kind| apply(kind, value, animation.as_deref()));
        });
    }
}

/// How a view is mounted.
pub trait ViewNode {
    /// Makes the elements of the view in the tree, with nothing above them, and returns the top
    /// one. Runs inside the scope of the mount, which owns the effects it makes.
    fn lower(&self, context: &LowerContext) -> ElementId;

    /// Whether the view is a `Text`: what gives a shape to the pointer over a `Text` is told apart
    /// from what gives it to other views.
    fn is_text(&self) -> bool {
        false
    }

    /// Whether the view is a `ForEach`, which a stack with selectable rows gives its selection to.
    fn is_for_each(&self) -> bool {
        false
    }

    /// The list, when the view is a `ForEach`.
    fn as_for_each(&self) -> Option<crate::view::foreach::ForEach> {
        None
    }

    /// Whether this view makes what `other`, a view of any kind, made: the same kind of view, with values that are
    /// the same. Elements that `other` made can then stand for this view, and are kept, with what they hold (their
    /// state, the focus, the place of a screen reader), where a view that changed would be made again: as SwiftUI does
    /// not touch a view that is equal to the one it shows. False where that is not known, which is always right.
    fn same_as(&self, _other: &dyn ViewNode) -> bool {
        false
    }

    /// The view as `Any`, for `same_as` to look at a view of its own kind: none for one that is never the same.
    fn as_any(&self) -> Option<&dyn Any> {
        None
    }

    /// Makes `id`, the element that `old` (a view of any kind) made, show this view, keeping what it holds: true
    /// where it does, false where it has to be made again, which is always right and what a view that does not
    /// know how does. `depth` is how many components inside the outermost that `id` stands for `old` is (a
    /// component is the element its body makes). Runs inside the scope that owns the effects of `id`.
    ///
    /// A view that does it updates the properties it bound with a name (`LowerContext::rebind`), and its children
    /// with `View::update_child`.
    fn update(
        &self,
        _old: &dyn ViewNode,
        _id: ElementId,
        _depth: usize,
        _context: &LowerContext,
    ) -> bool {
        false
    }

    /// Like [`update`](Self::update), distinguishing a transparent or component view that rebuilt
    /// its root element while preserving kept state from a full fallback.
    #[doc(hidden)]
    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> crate::view::update::UpdateOutcome {
        if self.update(old, id, depth, context) {
            crate::view::update::UpdateOutcome::Updated
        } else {
            crate::view::update::UpdateOutcome::Failed
        }
    }
}

/// An immutable description of what to show. Cheap to copy and to mount any number of times.
#[derive(Clone, Default)]
pub struct View {
    node: Option<Rc<dyn ViewNode>>,
}

impl View {
    /// A view that shows nothing.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Whether the view is the empty one, which shows nothing.
    pub fn is_empty(&self) -> bool {
        self.node.is_none()
    }

    pub fn new(node: impl ViewNode + 'static) -> Self {
        Self {
            node: Some(Rc::new(node)),
        }
    }

    /// A view whose `body` runs when it is mounted, once for each mount, in a scope of its own.
    pub fn component<F: Fn() -> View + 'static>(body: F) -> Self {
        Self::new(Deferred {
            body: Rc::new(body),
            compared: None,
            body_type: Some(std::any::TypeId::of::<F>()),
        })
    }

    /// Whether this view makes what `other` made (`ViewNode::same_as`): the same view, or one with the same values.
    pub fn same_as(&self, other: &View) -> bool {
        match (&self.node, &other.node) {
            (None, None) => true,
            (Some(node), Some(other)) => Rc::ptr_eq(node, other) || node.same_as(other.as_ref()),
            _ => false,
        }
    }

    /// Whether the view is a `Text` itself, and not a view around one.
    pub fn is_text(&self) -> bool {
        self.node.as_ref().is_some_and(|node| node.is_text())
    }

    /// Whether the view is a `ForEach` itself, and not a view around one.
    pub fn is_for_each(&self) -> bool {
        self.node.as_ref().is_some_and(|node| node.is_for_each())
    }

    /// The list, when the view is a `ForEach` itself: what a lazy stack is made of.
    pub fn as_for_each(&self) -> Option<crate::view::foreach::ForEach> {
        self.node.as_ref().and_then(|node| node.as_for_each())
    }

    /// Downcasts the underlying `ViewNode` when it exposes itself through [`ViewNode::as_any`].
    pub(crate) fn downcast_node<T: 'static>(&self) -> Option<&T> {
        self.node
            .as_ref()
            .and_then(|node| node.as_any())
            .and_then(|any| any.downcast_ref::<T>())
    }

    /// Mounts the view into the tree of `context`, in the environment of `context`.
    pub fn lower(&self, context: &LowerContext) -> ElementId {
        let Some(node) = &self.node else {
            return context.tree.insert(Empty);
        };

        // Bodies that run while the view is mounted read the environment where it is placed.
        let _environment = EnvironmentScope::enter(&context.environment);

        // Mounting reads state to make its effects, and none of it is read by what mounts it: a
        // body runs once for a mount, however it came about.
        untrack(|| node.lower(context))
    }
}

/// Whether `other`, a view of any kind, is of the kind of `one` and equal to it: `ViewNode::same_as` of a view whose
/// fields compare.
pub(crate) fn same_kind<T: PartialEq + 'static>(one: &T, other: &dyn ViewNode) -> bool {
    other
        .as_any()
        .and_then(|other| other.downcast_ref::<T>())
        .is_some_and(|other| one == other)
}

/// Whether `other`, a value of any kind, is of the kind of `one` and equal to it: the `same_as` of a layout or a
/// modifier whose fields compare.
pub(crate) fn same_value<T: PartialEq + 'static>(one: &T, other: &dyn Any) -> bool {
    other.downcast_ref::<T>().is_some_and(|other| one == other)
}

/// What can be made into a view.
pub trait IntoView {
    fn into_view(self) -> View;
}

impl IntoView for View {
    fn into_view(self) -> View {
        self
    }
}

impl IntoView for () {
    fn into_view(self) -> View {
        View::empty()
    }
}

impl<V: IntoView> IntoView for Option<V> {
    fn into_view(self) -> View {
        self.map_or_else(View::empty, IntoView::into_view)
    }
}

/// A view made of other views: the `body` runs once for each mount and says what it shows.
pub trait Component: 'static {
    fn body(&self) -> impl IntoView;

    /// Whether this component shows what `other` shows: what its body is made from, its props, is the same. A list
    /// keeps the row of an item that changed where the new row is the same as the old (`ViewNode::same_as`). False
    /// unless it is known; `#[component]` compares the props.
    fn same_as(&self, _other: &Self) -> bool
    where
        Self: Sized,
    {
        false
    }
}

impl<C: Component> IntoView for C {
    fn into_view(self) -> View {
        let component = Rc::new(self);
        let body = component.clone();

        View::new(Deferred {
            body: Rc::new(move || body.body().into_view()),
            compared: Some(Compared {
                value: component,
                same: same_component::<C>,
            }),
            body_type: None,
        })
    }
}

/// A component's value, and how it is compared with another component's.
struct Compared {
    value: Rc<dyn Any>,
    same: fn(&dyn Any, &dyn Any) -> bool,
}

fn same_component<C: Component>(one: &dyn Any, other: &dyn Any) -> bool {
    match (one.downcast_ref::<C>(), other.downcast_ref::<C>()) {
        (Some(one), Some(other)) => one.same_as(other),
        _ => false,
    }
}

struct Empty;

impl ElementKind for Empty {
    fn name(&self) -> &'static str {
        "Empty"
    }

    /// An empty view takes no place, and no space between what is around it.
    fn flattened_by_layouts(&self) -> bool {
        true
    }
}

/// What stands where a body failed.
struct BodyFailed;

impl ElementKind for BodyFailed {
    fn name(&self) -> &'static str {
        "BodyFailed"
    }
}

pub(crate) struct Deferred {
    body: Rc<dyn Fn() -> View>,
    /// The component the body is of: none for a body alone, which is never the same as another.
    compared: Option<Compared>,
    /// Closure type of `View::component`, so distinct closures never match in `of_same_component`.
    body_type: Option<std::any::TypeId>,
}

/// What a mounted body keeps to run again: its fields end in their order, the effects of the elements first.
pub(crate) struct BodyMount {
    /// Owns the effects of the elements that the body's view made.
    elements: RefCell<Scope>,
    /// Owns what the last run of the body made, which the view it made reads.
    run: RefCell<Scope>,
    /// The states of the body, which last from run to run.
    kept: KeptStates,
    /// The view the body made last, which its elements show.
    view: RefCell<View>,
}

impl BodyMount {
    /// Runs `body` in a fresh scope with `kept` states; returns `None` if it threw.
    fn run(kept: &KeptStates, body: impl FnOnce() -> View) -> Option<(Scope, View)> {
        let scope = Scope::new();
        let mut built = None;

        // The states are kept inside what catches a throw, so that a body that throws forgets none.
        scope.run(|| {
            run_app_code(AppCode::Body, || {
                built = Some(kept.run(body));
            })
        });

        built.map(|view| (scope, view))
    }

    /// Lowers a component or view-modifier body, attaching a `BodyMount` to the resulting element.
    pub(crate) fn lower_body(context: &LowerContext, body: impl FnOnce() -> View) -> ElementId {
        if !has_scope() {
            throw_usage("a view is mounted inside a scope that owns what it makes");
        }

        // The body's own: what it makes ends with them, and they end with the scope above.
        let kept = KeptStates::new();

        let Some((run, view)) = Self::run(&kept, body) else {
            // The body threw: what it made is gone with its scope, and a stand-in is shown.
            return context.tree.insert(BodyFailed);
        };

        let elements = Scope::new();
        let id = elements.run(|| view.lower(context));
        let mount = Rc::new(BodyMount {
            elements: RefCell::new(elements),
            run: RefCell::new(run),
            kept,
            view: RefCell::new(view),
        });

        context
            .tree
            .add_component(id, Rc::new(Rc::downgrade(&mount)));
        on_scope_end(move || drop(mount));

        id
    }

    /// Runs `body` again with its kept states, updating `id` in place or returning a replacement
    /// root element while preserving `KeptStates`.
    pub(crate) fn update_body(
        id: ElementId,
        depth: usize,
        context: &LowerContext,
        body: impl FnOnce() -> View,
    ) -> crate::view::update::UpdateOutcome {
        use crate::view::update::UpdateOutcome;

        let Some(mount) = context
            .tree
            .component(id, depth)
            .and_then(|mount| mount.downcast::<std::rc::Weak<BodyMount>>().ok())
            .and_then(|mount| mount.upgrade())
        else {
            return UpdateOutcome::Failed;
        };

        let Some((run, view)) = Self::run(&mount.kept, body) else {
            let made = context.tree.insert(BodyFailed);
            let old_elements = mount.elements.replace(Scope::new());
            let old_run = mount.run.replace(Scope::new());

            mount.view.replace(View::empty());
            context
                .tree
                .add_component(made, Rc::new(Rc::downgrade(&mount)));
            drop(old_elements);
            drop(old_run);

            return UpdateOutcome::Replaced(made);
        };

        let shown = mount.view.borrow().clone();
        let outcome = {
            let _guard = mount.elements.borrow().enter();

            view.update_outcome(&shown, id, depth + 1, context)
        };

        match outcome {
            UpdateOutcome::Updated => {
                // What the last run made ends once nothing that is shown reads it.
                let last = mount.run.replace(run);

                mount.view.replace(view);
                drop(last);

                UpdateOutcome::Updated
            }
            UpdateOutcome::Replaced(made) => {
                let last = mount.run.replace(run);

                mount.view.replace(view);
                context
                    .tree
                    .add_component(made, Rc::new(Rc::downgrade(&mount)));
                drop(last);

                UpdateOutcome::Replaced(made)
            }
            UpdateOutcome::Failed => {
                let new_elements = Scope::new();
                let made = new_elements.run(|| untrack(|| view.lower(context)));
                let old_elements = mount.elements.replace(new_elements);
                let old_run = mount.run.replace(run);

                mount.view.replace(view);
                context
                    .tree
                    .add_component(made, Rc::new(Rc::downgrade(&mount)));
                // End old element effects before the caller removes `id`.
                drop(old_elements);
                drop(old_run);

                UpdateOutcome::Replaced(made)
            }
        }
    }
}

impl Deferred {
    /// Whether `other` is a body of the same component, whose elements this body can update.
    fn of_same_component(&self, other: &Deferred) -> bool {
        match (&self.compared, &other.compared) {
            (Some(one), Some(other)) => {
                one.value.as_ref().type_id() == other.value.as_ref().type_id()
            }
            (None, None) => self.body_type.is_some() && self.body_type == other.body_type,
            _ => false,
        }
    }
}

impl ViewNode for Deferred {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        let other = other
            .as_any()
            .and_then(|other| other.downcast_ref::<Deferred>());

        match (
            &self.compared,
            other.and_then(|other| other.compared.as_ref()),
        ) {
            (Some(one), Some(other)) => (one.same)(one.value.as_ref(), other.value.as_ref()),
            _ => false,
        }
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        BodyMount::lower_body(context, || (self.body)())
    }

    /// Runs the body again, with the states it made, and updates the elements of the view it made last to show the
    /// view it makes now.
    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> bool {
        matches!(
            self.update_outcome(old, id, depth, context),
            crate::view::update::UpdateOutcome::Updated
        )
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> crate::view::update::UpdateOutcome {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Deferred>()) else {
            return crate::view::update::UpdateOutcome::Failed;
        };

        if !self.of_same_component(old) {
            return crate::view::update::UpdateOutcome::Failed;
        }

        BodyMount::update_body(id, depth, context, || (self.body)())
    }
}

/// A view that holds others, in order: they are laid out as in a vertical stack.
pub struct Group;

impl Group {
    pub fn of(children: Vec<View>) -> View {
        container(VStackLayout::default(), children)
    }
}

/// A view mounted in a tree. Dropping it unmounts the view: its effects and timers end first, then
/// its elements are removed.
pub struct Mount {
    tree: TreeRef,
    root: ElementId,
    scope: Option<Scope>,
}

impl Mount {
    /// Mounts `view` in `tree`, in `environment`.
    ///
    /// Outside an app run a panic of a body is raised here; what was made until then, effects and
    /// elements, is ended and removed first.
    pub fn new(tree: &TreeRef, view: &View, environment: EnvironmentValues) -> Self {
        let scope = Scope::new();
        let context = LowerContext::new(tree.clone(), environment);

        tree.begin_recording();

        let lowered = catch_unwind(AssertUnwindSafe(|| scope.run(|| view.lower(&context))));
        let made = tree.end_recording();

        match lowered {
            Ok(root) => {
                let root_env = context.environment().clone();

                scope.run(|| {
                    if root_env.contains::<crate::environment::system::LayoutDirectionKey>() {
                        let env = root_env.clone();
                        let weak = tree.downgrade();
                        let first = Cell::new(true);

                        effect(move || {
                            let dir = env.get::<crate::environment::system::LayoutDirectionKey>();
                            if let Some(tree) = weak.upgrade() {
                                let changed = tree.set_root_layout_direction(dir);
                                if !first.replace(false) && changed {
                                    tree.invalidate_layout_subtree(root);
                                }
                            }
                        });
                    }

                    if root_env.contains::<crate::environment::system::ReducedMotionKey>() {
                        let env = root_env;
                        let weak = tree.downgrade();

                        effect(move || {
                            let reduced = env.get::<crate::environment::system::ReducedMotionKey>();
                            if let Some(tree) = weak.upgrade() {
                                tree.set_root_reduced_motion(reduced);
                            }
                        });
                    }
                });

                Self {
                    tree: tree.clone(),
                    root,
                    scope: Some(scope),
                }
            }
            Err(payload) => {
                // Effects end before elements go, as when a mount ends; what has no parent is
                // the top of what was made, and takes the rest with it.
                drop(scope);

                for id in made {
                    if tree.contains(id) && tree.parent(id).is_none() {
                        tree.remove(id);
                    }
                }

                resume_unwind(payload)
            }
        }
    }

    pub fn root(&self) -> ElementId {
        self.root
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        // Effects and timers end before any element is destroyed.
        drop(self.scope.take());

        self.tree.remove(self.root);
    }
}

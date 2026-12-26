//! Updating in place: the elements that a view made are made to show another view of the same kind, and keep
//! what they hold (their state, the focus, the place of a screen reader), as SwiftUI updates a view.

use crate::environment::prop::Prop;
use crate::environment::{EnvironmentScope, EnvironmentValues};
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::tree::{Change, ElementId, ElementKind, WeakTreeRef};
use crate::view::{LowerContext, View, ViewNode};
use elg_animation::{Animation, current_animation};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_reactive::{Scope, State, effect, has_scope, on_scope_end, untrack};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Apply<K, T> = dyn Fn(&mut K, T, Option<&Animation>) -> Change;

/// Outcome of attempting to update an existing element in place.
#[doc(hidden)]
pub enum UpdateOutcome {
    /// Updated `id` in place.
    Updated,
    /// Built a replacement element (preserving component state) that should replace `id`.
    Replaced(ElementId),
    /// Could not update in place; caller should lower the new view from scratch.
    Failed,
}

/// A property of an element that follows a prop which can be swapped for another.
struct Binding<K, T: 'static> {
    prop: RefCell<Prop<T>>,
    environment: RefCell<EnvironmentValues>,
    apply: Rc<Apply<K, T>>,
    /// Whether a change of the value glides, in an animation that the change is made in.
    animated: bool,
    /// Rises when the prop is swapped: what the effect that follows the prop depends on, once there is one.
    swapped: Cell<Option<State<u64>>>,
}

impl LowerContext {
    /// Like [`bind`](Self::bind), and the binding is kept with the element under `name`, so that a view of its
    /// kind that updates it in place gives it a new prop ([`rebind`](Self::rebind)).
    ///
    /// Must be called while a scope is current, which owns the effect.
    pub fn bind_as<K: ElementKind, T: Clone + 'static>(
        &self,
        id: ElementId,
        name: &'static str,
        prop: Prop<T>,
        apply: impl Fn(&mut K, T) -> Change + 'static,
    ) {
        self.keep_bound(id, name, prop, false, move |kind, value, _| {
            apply(kind, value)
        });
    }

    /// Like [`bind_animated`](Self::bind_animated), and the binding is kept with the element under `name` (see
    /// [`bind_as`](Self::bind_as)).
    pub fn bind_animated_as<K: ElementKind, T: Clone + 'static>(
        &self,
        id: ElementId,
        name: &'static str,
        prop: Prop<T>,
        apply: impl Fn(&mut K, T, Option<&Animation>) -> Change + 'static,
    ) {
        self.keep_bound(id, name, prop, true, apply);
    }

    fn keep_bound<K: ElementKind, T: Clone + 'static>(
        &self,
        id: ElementId,
        name: &'static str,
        prop: Prop<T>,
        animated: bool,
        apply: impl Fn(&mut K, T, Option<&Animation>) -> Change + 'static,
    ) {
        let binding = Rc::new(Binding {
            prop: RefCell::new(prop.clone()),
            environment: RefCell::new(self.environment.clone()),
            apply: Rc::new(apply),
            animated,
            swapped: Cell::new(None),
        });

        match prop.static_value() {
            // A value that does not change needs no effect until another prop takes its place.
            Some(value) => {
                let value = value.clone();

                self.tree
                    .update_kind::<K>(id, |kind| (binding.apply)(kind, value, None));
            }
            None => self.follow(id, &binding, true),
        }

        self.tree.keep_binding(id, name, binding);
    }

    /// Gives the property that the element binds under `name` (with [`bind_as`](Self::bind_as)) the prop `prop`.
    /// False where the element has no such binding, of a property of type `T` of an element of kind `K`.
    ///
    /// Must be called while the scope that owns the element's effects is current.
    pub fn rebind<K: ElementKind, T: Clone + PartialEq + 'static>(
        &self,
        id: ElementId,
        name: &'static str,
        prop: Prop<T>,
    ) -> bool {
        let Some(binding) = self
            .tree
            .binding(id, name)
            .and_then(|binding| binding.downcast::<Binding<K, T>>().ok())
        else {
            return false;
        };

        let same_prop = *binding.prop.borrow() == prop;

        // A static value does not depend on environment, so an equal static prop is a true no-op.
        if same_prop && prop.static_value().is_some() {
            return true;
        }

        *binding.environment.borrow_mut() = self.environment.clone();

        if !same_prop {
            binding.prop.replace(prop.clone());
        }

        match binding.swapped.get() {
            Some(swapped) => swapped.set(swapped.peek() + 1),
            None => match prop.static_value() {
                // Rebinding a static prop to another static prop needs no reactive effect.
                Some(value) => {
                    follow_value(&self.tree.downgrade(), id, &binding, value.clone(), false)
                }
                // The value glides from what it was, as a change that the element sees.
                None => self.follow(id, &binding, false),
            },
        }

        true
    }

    /// Makes the effect that gives the element the value of the binding's prop, and of the props that take its
    /// place. The first value glides only if it is not `first`, the value the element starts with.
    fn follow<K: ElementKind, T: Clone + 'static>(
        &self,
        id: ElementId,
        binding: &Rc<Binding<K, T>>,
        first: bool,
    ) {
        let swapped = State::new(0_u64);

        binding.swapped.set(Some(swapped));

        let (binding, tree) = (binding.clone(), self.tree.downgrade());
        let starting = Cell::new(first);

        effect(move || {
            swapped.get();

            let prop = binding.prop.borrow().clone();
            let environment = binding.environment.borrow().clone();
            let value = prop.get(&environment);

            follow_value(&tree, id, &binding, value, starting.replace(false));
        });
    }
}

/// Gives the element `value`, gliding to it where the binding glides and it is not the first.
fn follow_value<K: ElementKind, T: 'static>(
    tree: &WeakTreeRef,
    id: ElementId,
    binding: &Binding<K, T>,
    value: T,
    starting: bool,
) {
    let Some(tree) = tree.upgrade() else {
        return;
    };

    let animation = binding
        .animated
        .then(|| current_animation().or_else(|| tree.implicit_animation_of(id)))
        .flatten()
        .filter(|_| !starting);
    let animation = tree.effective_animation(id, animation);

    tree.update_kind::<K>(id, |kind| {
        (binding.apply)(kind, value, animation.as_deref())
    });
}

/// Registers a single cleanup on the current scope so child owned scopes under `parent` end
/// whenever the enclosing scope ends (even before elements are removed from the tree).
pub(crate) fn watch_owned_children(context: &LowerContext, parent: ElementId) {
    if has_scope() {
        let tree = context.tree().downgrade();

        on_scope_end(move || {
            if let Some(tree) = tree.upgrade() {
                tree.end_subtree_scopes(parent);
            }
        });
    }
}

impl View {
    /// Lowers this view in a scope owned by the returned element, so replacing the child later
    /// disposes its effects, states, and hooks immediately instead of leaking into the parent scope.
    pub(crate) fn lower_owned(&self, context: &LowerContext) -> ElementId {
        let scope = Scope::new();
        let made = scope.run(|| untrack(|| self.lower(context)));

        context.tree().own_scope(made, scope);

        made
    }

    /// Like [`update`](Self::update), but distinguishes a component that built a replacement root
    /// element while preserving its kept state from a full fallback.
    pub(crate) fn update_outcome(
        &self,
        old: &View,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> UpdateOutcome {
        if self.same_as(old) {
            return UpdateOutcome::Updated;
        }

        let _environment = EnvironmentScope::enter(&context.environment);

        match (&self.node, &old.node) {
            (Some(node), Some(old)) => node.update_outcome(old.as_ref(), id, depth, context),
            _ => UpdateOutcome::Failed,
        }
    }

    /// Makes `id`, a child of `parent` that `old` made, show this view: updated in place where it can be, and else
    /// made again in its place, in a scope of its own that ends with the new element.
    pub(crate) fn update_child(
        &self,
        old: &View,
        parent: ElementId,
        id: ElementId,
        context: &LowerContext,
    ) {
        match context
            .tree()
            .with_owned_scope(id, || self.update_outcome(old, id, 0, context))
        {
            UpdateOutcome::Updated => {}
            UpdateOutcome::Replaced(made) => {
                // The component that goes on in the new element is held by the scope of the old one.
                context
                    .tree()
                    .replace_child_and_keep_scope(parent, id, made);
            }
            UpdateOutcome::Failed => {
                let made = self.lower_owned(context);

                context.tree().replace_child(parent, id, made);
            }
        }
    }
}

/// Updates the one child of `id`, which `old` made, to show `new`; false where `id` has not one child.
pub(crate) fn update_only_child(
    new: &View,
    old: &View,
    id: ElementId,
    context: &LowerContext,
) -> bool {
    let children = context.tree().children(id);
    let [child] = children[..] else {
        return false;
    };

    new.update_child(old, id, child, context);

    true
}

/// An updatable view slot for style-bodied controls: the control hands [`view`](Self::view) to
/// `make_body` once, and later calls [`update`](Self::update) to reconcile the mounted child in
/// place without re-running `make_body`.
#[derive(Clone)]
pub(crate) struct ViewSlot {
    inner: Rc<ViewSlotInner>,
}

struct ViewSlotInner {
    current: RefCell<View>,
    mounted: RefCell<Vec<(ElementId, LowerContext)>>,
}

impl ViewSlot {
    pub(crate) fn new(view: View) -> Self {
        Self {
            inner: Rc::new(ViewSlotInner {
                current: RefCell::new(view),
                mounted: RefCell::new(Vec::new()),
            }),
        }
    }

    pub(crate) fn view(&self) -> View {
        View::new(ViewSlotNode {
            inner: self.inner.clone(),
        })
    }

    /// Replaces the stored view and updates any currently mounted slot elements in place.
    pub(crate) fn update(&self, view: &View) {
        let old = self.inner.current.replace(view.clone());
        let mounted: Vec<(ElementId, LowerContext)> = self.inner.mounted.borrow().clone();

        for (slot_id, slot_ctx) in mounted {
            if slot_ctx.tree().contains(slot_id) {
                update_only_child(view, &old, slot_id, &slot_ctx);
            }
        }
    }
}

struct ViewSlotNode {
    inner: Rc<ViewSlotInner>,
}

impl ViewNode for ViewSlotNode {
    fn is_text(&self) -> bool {
        self.inner.current.borrow().is_text()
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(ViewSlotElement);

        watch_owned_children(context, id);

        let child = self.inner.current.borrow().lower_owned(context);

        context.tree().attach(id, child);
        self.inner.mounted.borrow_mut().push((id, context.clone()));

        if has_scope() {
            let weak = Rc::downgrade(&self.inner);

            on_scope_end(move || {
                if let Some(inner) = weak.upgrade() {
                    inner
                        .mounted
                        .borrow_mut()
                        .retain(|(mounted, _)| *mounted != id);
                }
            });
        }

        id
    }
}

struct ViewSlotElement;

impl ElementKind for ViewSlotElement {
    fn name(&self) -> &'static str {
        "ViewSlot"
    }

    fn flattened_by_layouts(&self) -> bool {
        true
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        self.wrapped_child(layout, id)
            .map_or(Size::default(), |child| {
                layout.size_that_fits(child, proposal)
            })
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        if let Some(child) = self.wrapped_child(layout, id) {
            layout.place(child, Point::new(bounds.x, bounds.y), proposal);
        }
    }

    fn wrapped_child(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(child) = self.wrapped_child(layout, id) {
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
        self.wrapped_child(layout, id)
            .is_some_and(|child| layout.hit_test(child, point, path))
    }
}

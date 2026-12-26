//! Explicit view identity: keying a view so changing its key tears down its scope and state,
//! remounts it fresh, and runs enter/exit transitions.

use crate::environment::prop::Prop;
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::tree::{ElementId, ElementKind, TreeRef};
use crate::view::transition::ExitingChildren;
use crate::view::update::UpdateOutcome;
use crate::view::{LowerContext, View, ViewNode};
use elg_animation::{Transition, current_animation};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_reactive::{Scope, State, effect, on_scope_end, untrack};
use std::cell::RefCell;
use std::rc::Rc;

/// A view keyed by a value of type `K`. While the key stays equal, the mounted view and its state
/// are preserved and updated in place; when the key changes, the previous scope ends, its element
/// exits (animating if a transition and animation are active), and a fresh mount replaces it.
pub(crate) struct IdNode<K: Clone + PartialEq + 'static> {
    pub(crate) content: View,
    pub(crate) key: Prop<K>,
}

struct IdShown<K> {
    key: Option<K>,
    scope: Option<Scope>,
    /// The child directly attached to `holder` (may be a transition wrapper around `lowered`).
    element: Option<ElementId>,
    /// The element returned by `content.lower(context)` before transition wrapping.
    lowered: Option<ElementId>,
    /// The view that produced `lowered`.
    view: View,
    /// Exiting children still playing their out-transitions.
    exiting: ExitingChildren,
}

impl<K> Default for IdShown<K> {
    fn default() -> Self {
        Self {
            key: None,
            scope: None,
            element: None,
            lowered: None,
            view: View::empty(),
            exiting: ExitingChildren::default(),
        }
    }
}

struct IdShared<K: 'static> {
    key: RefCell<Prop<K>>,
    content: RefCell<View>,
    context: RefCell<LowerContext>,
    shown: Rc<RefCell<IdShown<K>>>,
    swapped: State<u64>,
}

impl<K: Clone + PartialEq + 'static> ViewNode for IdNode<K> {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<IdNode<K>>())
            .is_some_and(|other| self.key == other.key && self.content.same_as(&other.content))
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let shown: Rc<RefCell<IdShown<K>>> = Rc::default();
        let exiting = shown.borrow().exiting.clone();
        let holder = context.tree().insert(IdElement {
            exiting: exiting.clone(),
        });

        exiting.register_sync(context.tree(), holder);

        let shared = Rc::new(IdShared {
            key: RefCell::new(self.key.clone()),
            content: RefCell::new(self.content.clone()),
            context: RefCell::new(context.clone()),
            shown: shown.clone(),
            swapped: State::new(0),
        });

        context
            .tree()
            .keep_binding(holder, "identity", shared.clone());

        let tree = context.tree().clone();
        let ending = shown.clone();

        effect(move || {
            shared.swapped.get();

            let (key_prop, env) = (
                shared.key.borrow().clone(),
                shared.context.borrow().environment().clone(),
            );
            let next_key = key_prop.get(&env);

            untrack(|| {
                if shared.shown.borrow().key.as_ref() == Some(&next_key) {
                    return;
                }

                let view = shared.content.borrow().clone();
                let ctx = shared.context.borrow().clone();

                remount(&tree, &ctx, holder, &shared.shown, &view);

                shared.shown.borrow_mut().key = Some(next_key);
            });
        });

        on_scope_end(move || {
            let scope = ending.borrow_mut().scope.take();

            drop(scope);
        });

        holder
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<IdNode<K>>()) else {
            return false;
        };

        let Some(shared) = context
            .tree()
            .binding(id, "identity")
            .and_then(|shared| shared.downcast::<IdShared<K>>().ok())
        else {
            return false;
        };

        *shared.key.borrow_mut() = self.key.clone();
        *shared.content.borrow_mut() = self.content.clone();
        *shared.context.borrow_mut() = context.clone();

        let next_key = untrack(|| self.key.get(context.environment()));
        let same_key = shared.shown.borrow().key.as_ref() == Some(&next_key);

        if same_key {
            let (scope, lowered, old_element, old_view) = {
                let mut shown = shared.shown.borrow_mut();

                (
                    shown.scope.take(),
                    shown.lowered,
                    shown.element,
                    shown.view.clone(),
                )
            };

            if let (Some(scope), Some(lowered), Some(old_element)) = (scope, lowered, old_element) {
                let outcome = scope.run(|| {
                    untrack(|| self.content.update_outcome(&old_view, lowered, 0, context))
                });

                match outcome {
                    UpdateOutcome::Updated => {
                        let mut shown = shared.shown.borrow_mut();

                        shown.scope = Some(scope);
                        shown.view = self.content.clone();
                    }
                    UpdateOutcome::Replaced(made) => {
                        let replaced_element = if old_element == lowered {
                            context.tree().replace_child(id, old_element, made);
                            made
                        } else if let Some(parent) = context.tree().parent(lowered) {
                            context.tree().replace_child(parent, lowered, made);
                            old_element
                        } else {
                            context.tree().replace_child(id, old_element, made);
                            made
                        };

                        let mut shown = shared.shown.borrow_mut();

                        shown.scope = Some(scope);
                        shown.element = Some(replaced_element);
                        shown.lowered = Some(made);
                        shown.view = self.content.clone();
                    }
                    UpdateOutcome::Failed => {
                        drop(scope);
                        context.tree().remove(old_element);

                        let next_scope = Scope::new();
                        let next_lowered =
                            next_scope.run(|| untrack(|| self.content.lower(context)));
                        let next_element = context
                            .tree()
                            .with_transition(next_lowered, Transition::opacity());

                        context.tree().attach(id, next_element);
                        context.tree().invalidate_layout(id);

                        let mut shown = shared.shown.borrow_mut();

                        shown.scope = Some(next_scope);
                        shown.element = Some(next_element);
                        shown.lowered = Some(next_lowered);
                        shown.view = self.content.clone();
                    }
                }
            } else {
                remount(context.tree(), context, id, &shared.shown, &self.content);
                shared.shown.borrow_mut().key = Some(next_key);
            }
        } else {
            remount(context.tree(), context, id, &shared.shown, &self.content);
            shared.shown.borrow_mut().key = Some(next_key);
        }

        if self.key != old.key || self.key.needs_environment() {
            shared.swapped.set(shared.swapped.peek() + 1);
        }

        true
    }
}

/// Tears down the currently mounted view and mounts a fresh copy of `view` under `holder`.
fn remount<K>(
    tree: &TreeRef,
    context: &LowerContext,
    holder: ElementId,
    shown: &Rc<RefCell<IdShown<K>>>,
    view: &View,
) {
    let (old_scope, old_element, first) = {
        let mut shown = shown.borrow_mut();
        shown.lowered = None;

        (
            shown.scope.take(),
            shown.element.take(),
            shown.key.is_none(),
        )
    };

    let animation = current_animation()
        .or_else(|| tree.implicit_animation_of(holder))
        .filter(|_| !first);

    // End the previous scope before detaching or animating out its elements.
    drop(old_scope);

    if let Some(old) = old_element {
        let exiting = shown.borrow().exiting.clone();

        exiting.remove_or_exit(tree, old, animation.as_deref(), ());
    }

    let scope = Scope::new();
    let lowered = scope.run(|| view.lower(context));
    let element = tree.with_transition(lowered, Transition::opacity());

    tree.transition_in(element, animation.as_deref());

    tree.attach(holder, element);
    tree.invalidate_layout(holder);

    let mut shown = shown.borrow_mut();

    shown.scope = Some(scope);
    shown.element = Some(element);
    shown.lowered = Some(lowered);
    shown.view = view.clone();
}

/// Transparent layout holder for an explicitly keyed view and any exiting instances animating out.
struct IdElement {
    exiting: ExitingChildren,
}

impl IdElement {
    fn content(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout
            .children(id)
            .into_iter()
            .rfind(|child| !self.exiting.contains(*child))
    }
}

impl ElementKind for IdElement {
    fn name(&self) -> &'static str {
        "Id"
    }

    fn flattened_by_layouts(&self) -> bool {
        true
    }

    fn exiting_children(&self) -> Vec<ElementId> {
        self.exiting.ids()
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        self.content(layout, id).map_or(Size::default(), |content| {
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
        if let Some(content) = self.content(layout, id) {
            layout.place(content, Point::new(bounds.x, bounds.y), proposal);
        }
    }

    fn wrapped_child(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        self.content(layout, id)
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let leaving = self.exiting.ids();

        for old in &leaving {
            layout.paint(*old, list);
        }

        if let Some(content) = self.content(layout, id) {
            layout.paint(content, list);
        }

        if leaving.iter().any(|old| layout.exit_finished(*old)) {
            layout.request_sync(id);

            list.animating = true;
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        self.content(layout, id)
            .is_some_and(|content| layout.hit_test(content, point, path))
    }
}

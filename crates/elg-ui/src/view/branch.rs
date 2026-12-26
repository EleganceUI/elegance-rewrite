//! A view that is one of two, by a condition: switching ends the views of the one that was, with
//! what they made, and makes the other.

use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::tree::{ElementId, ElementKind, TreeRef};
use crate::view::transition::ExitingChildren;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::{Transition, current_animation};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_reactive::{Scope, State, effect, on_scope_end, untrack};
use std::cell::RefCell;
use std::rc::Rc;

/// One of two views, by a condition. Switching removes the views of the branch that was, including
/// the state made inside them, and builds the other. Inside a stack the branch that is shown is a
/// direct child of the stack, and an empty one takes no room.
pub struct If {
    condition: Prop<bool>,
    then: View,
    otherwise: View,
}

#[crate::dot_helpers]
impl If {
    /// `then` while `condition` is true, and nothing while it is not.
    pub fn new(condition: impl IntoProp<bool>, then: impl IntoView) -> Self {
        Self {
            condition: condition.into_prop(),
            then: then.into_view(),
            otherwise: View::empty(),
        }
    }

    /// What is shown while the condition is false.
    pub fn otherwise(mut self, view: impl IntoView) -> Self {
        self.otherwise = view.into_view();

        self
    }
}

impl IntoView for If {
    fn into_view(self) -> View {
        View::new(self)
    }
}

/// What is shown now, and the scope that owns what it made.
#[derive(Default)]
struct Shown {
    branch: Option<bool>,
    scope: Option<Scope>,
    /// The child directly attached to `holder` (may be a transition wrapper around `lowered`).
    element: Option<ElementId>,
    /// The element returned by `view.lower(context)` before transition wrapping.
    lowered: Option<ElementId>,
    /// The view that made `lowered`.
    view: View,
    /// What went and is still on its way out, with what drew it.
    exiting: ExitingChildren,
}

struct BranchShared {
    condition: RefCell<Prop<bool>>,
    then: RefCell<View>,
    otherwise: RefCell<View>,
    context: RefCell<LowerContext>,
    shown: Rc<RefCell<Shown>>,
    swapped: State<u64>,
}

impl ViewNode for If {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<If>())
            .is_some_and(|other| {
                self.condition == other.condition
                    && self.then.same_as(&other.then)
                    && self.otherwise.same_as(&other.otherwise)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let shown: Rc<RefCell<Shown>> = Rc::default();
        let exiting = shown.borrow().exiting.clone();
        let holder = context.tree().insert(BranchElement {
            exiting: exiting.clone(),
        });

        // What finished leaving is removed after a layout, outside it.
        exiting.register_sync(context.tree(), holder);

        let shared = Rc::new(BranchShared {
            condition: RefCell::new(self.condition.clone()),
            then: RefCell::new(self.then.clone()),
            otherwise: RefCell::new(self.otherwise.clone()),
            context: RefCell::new(context.clone()),
            shown: shown.clone(),
            swapped: State::new(0),
        });

        context
            .tree()
            .keep_binding(holder, "branch", shared.clone());

        let tree = context.tree().clone();
        let ending = shown.clone();

        effect(move || {
            shared.swapped.get();

            let (condition, env) = (
                shared.condition.borrow().clone(),
                shared.context.borrow().environment().clone(),
            );
            let on = condition.get(&env);

            untrack(|| {
                if shared.shown.borrow().branch == Some(on) {
                    return;
                }

                let view = if on {
                    shared.then.borrow().clone()
                } else {
                    shared.otherwise.borrow().clone()
                };
                let ctx = shared.context.borrow().clone();

                switch(&tree, &ctx, holder, &shared.shown, &view);

                shared.shown.borrow_mut().branch = Some(on);
            });
        });

        // What it made ends with the scope above, effects first.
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
        use crate::view::update::UpdateOutcome;

        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<If>()) else {
            return false;
        };

        let Some(shared) = context
            .tree()
            .binding(id, "branch")
            .and_then(|shared| shared.downcast::<BranchShared>().ok())
        else {
            return false;
        };

        *shared.condition.borrow_mut() = self.condition.clone();
        *shared.then.borrow_mut() = self.then.clone();
        *shared.otherwise.borrow_mut() = self.otherwise.clone();
        *shared.context.borrow_mut() = context.clone();

        let on = untrack(|| self.condition.get(context.environment()));
        let active_view = if on { &self.then } else { &self.otherwise };
        let current_branch = shared.shown.borrow().branch;

        if current_branch == Some(on) {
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
                let outcome = scope
                    .run(|| untrack(|| active_view.update_outcome(&old_view, lowered, 0, context)));

                match outcome {
                    UpdateOutcome::Updated => {
                        let mut shown = shared.shown.borrow_mut();

                        shown.scope = Some(scope);
                        shown.view = active_view.clone();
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
                        shown.view = active_view.clone();
                    }
                    UpdateOutcome::Failed => {
                        // Rebuild the active branch in place without an exit transition.
                        drop(scope);
                        context.tree().remove(old_element);

                        let next_scope = Scope::new();
                        let next_lowered =
                            next_scope.run(|| untrack(|| active_view.lower(context)));
                        let next_element = context
                            .tree()
                            .with_transition(next_lowered, Transition::opacity());

                        context.tree().attach(id, next_element);
                        context.tree().invalidate_layout(id);

                        let mut shown = shared.shown.borrow_mut();

                        shown.scope = Some(next_scope);
                        shown.element = Some(next_element);
                        shown.lowered = Some(next_lowered);
                        shown.view = active_view.clone();
                    }
                }
            } else {
                switch(context.tree(), context, id, &shared.shown, active_view);
                shared.shown.borrow_mut().branch = Some(on);
            }
        } else {
            switch(context.tree(), context, id, &shared.shown, active_view);
            shared.shown.borrow_mut().branch = Some(on);
        }

        if self.condition != old.condition {
            shared.swapped.set(shared.swapped.peek() + 1);
        }

        true
    }
}

/// Ends the branch that is shown, and shows `view`.
fn switch(
    tree: &TreeRef,
    context: &LowerContext,
    holder: ElementId,
    shown: &Rc<RefCell<Shown>>,
    view: &View,
) {
    // What the old branch made ends before its elements go.
    let (old_scope, old_element, first) = {
        let mut shown = shown.borrow_mut();
        shown.lowered = None;

        (
            shown.scope.take(),
            shown.element.take(),
            shown.branch.is_none(),
        )
    };

    // The change is animated if what made it was, and the first view is not.
    let animation = current_animation().filter(|_| !first);

    drop(old_scope);

    if let Some(old) = old_element {
        let exiting = shown.borrow().exiting.clone();

        // It stays as it was while it leaves; with nothing to animate it goes at once.
        exiting.remove_or_exit(tree, old, animation.as_deref(), ());
    }

    let scope = Scope::new();
    let lowered = scope.run(|| view.lower(context));
    let element = tree.with_transition(lowered, Transition::opacity());

    tree.attach(holder, element);
    tree.transition_in(element, animation.as_deref());
    tree.invalidate_layout(holder);

    let mut shown = shown.borrow_mut();

    shown.scope = Some(scope);
    shown.element = Some(element);
    shown.lowered = Some(lowered);
    shown.view = view.clone();
}

/// Where the branch that is shown is: it takes the place of it, and lays out as it does.
struct BranchElement {
    exiting: ExitingChildren,
}

impl BranchElement {
    /// What is shown now: the last of the children that are not leaving.
    fn content(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout
            .children(id)
            .into_iter()
            .rfind(|child| !self.exiting.contains(*child))
    }
}

impl ElementKind for BranchElement {
    fn name(&self) -> &'static str {
        "If"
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

        // What is leaving is drawn where it was, behind what came.
        for old in &leaving {
            layout.paint(*old, list);
        }

        if let Some(content) = self.content(layout, id) {
            layout.paint(content, list);
        }

        // What is over is removed by the layout that follows.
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

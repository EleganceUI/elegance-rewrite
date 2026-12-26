//! View lifecycle hooks, reactive value observers, view-scoped tasks, and explicit view identity.

use crate::environment::EnvironmentValues;
use crate::environment::prop::Prop;
use crate::events::callback;
use crate::tree::ElementId;
use crate::view::foreach::ItemKey;
use crate::view::identity::IdNode;
use crate::view::task::{TaskContext, TaskIdNode, TaskNode};
use crate::view::transition::Watch;
use crate::view::update::UpdateOutcome;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_reactive::{
    Binding, Computed, Signal, State, current_scope_ref, effect, on_scope_end,
    queue_lifecycle_action, untrack,
};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A value or reactive source whose changes can be observed by [`LifecycleExt::on_change`],
/// [`LifecycleExt::task_id`], and [`LifecycleExt::id`].
///
/// Using an associated `Value` type keeps literal keys (`1`, `"tab"`) and reactive handles
/// (`State<T>`, `Computed<T>`, `Binding<T>`, `Signal<T>`, `Prop<T>`, `Watch(|| ...)`)
/// unambiguous without type annotations.
pub trait ObservedValue {
    type Value: Clone + PartialEq + 'static;

    fn into_observed_prop(self) -> Prop<Self::Value>;
}

impl<T: Clone + PartialEq + 'static> ObservedValue for State<T> {
    type Value = T;

    fn into_observed_prop(self) -> Prop<T> {
        Prop::from_fn(move || self.get())
    }
}

impl<T: Clone + PartialEq + 'static> ObservedValue for Computed<T> {
    type Value = T;

    fn into_observed_prop(self) -> Prop<T> {
        Prop::from_fn(move || self.get())
    }
}

impl<T: Clone + PartialEq + 'static> ObservedValue for Binding<T> {
    type Value = T;

    fn into_observed_prop(self) -> Prop<T> {
        Prop::from_fn(move || self.get())
    }
}

impl<T: Clone + PartialEq + 'static> ObservedValue for Signal<T> {
    type Value = T;

    fn into_observed_prop(self) -> Prop<T> {
        Prop::from_fn(move || self.get())
    }
}

impl<T: Clone + PartialEq + 'static> ObservedValue for Prop<T> {
    type Value = T;

    fn into_observed_prop(self) -> Prop<T> {
        self
    }
}

impl<T: Clone + PartialEq + 'static, F: Fn() -> T + 'static> ObservedValue for Watch<F> {
    type Value = T;

    fn into_observed_prop(self) -> Prop<T> {
        Prop::from_fn(self.0)
    }
}

impl<T: Clone + PartialEq + 'static> ObservedValue for Option<T> {
    type Value = Option<T>;

    fn into_observed_prop(self) -> Prop<Option<T>> {
        Prop::Value(self)
    }
}

impl ObservedValue for &str {
    type Value = String;

    fn into_observed_prop(self) -> Prop<String> {
        Prop::Value(self.to_owned())
    }
}

impl ObservedValue for &String {
    type Value = String;

    fn into_observed_prop(self) -> Prop<String> {
        Prop::Value(self.clone())
    }
}

macro_rules! plain_observed {
    ($($ty:ty),* $(,)?) => {$(
        impl ObservedValue for $ty {
            type Value = $ty;

            fn into_observed_prop(self) -> Prop<$ty> {
                Prop::Value(self)
            }
        }
    )*};
}

plain_observed!(
    bool, char, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64, String, ItemKey,
);

/// Options for [`LifecycleExt::on_change_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OnChangeOptions {
    /// When true, runs the action once on mount with `(initial, initial)`.
    pub initial: bool,
}

#[crate::dot_helpers]
impl OnChangeOptions {
    /// Runs the action once on mount with the initial value as both `old` and `new`.
    pub fn initial(mut self, initial: bool) -> Self {
        self.initial = initial;

        self
    }
}

/// What a view that appears and goes does, kept by the node.
struct Lifecycle {
    content: View,
    appear: Option<Rc<dyn Fn()>>,
    disappear: Option<Rc<dyn Fn()>>,
}

/// Where a view is in its life: it appears once the update that made it is over, and is gone with
/// the scope it was made in.
#[derive(Default)]
struct Life {
    appeared: Cell<bool>,
    gone: Cell<bool>,
    appear: RefCell<Option<Rc<dyn Fn()>>>,
    disappear: RefCell<Option<Rc<dyn Fn()>>>,
}

impl ViewNode for Lifecycle {
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = self.content.lower(context);
        let life = Rc::new(Life {
            appeared: Cell::new(false),
            gone: Cell::new(false),
            appear: RefCell::new(self.appear.clone()),
            disappear: RefCell::new(self.disappear.clone()),
        });
        let scope = current_scope_ref();

        context.tree().add_component(id, life.clone());

        let appearing = life.clone();

        // After the update that added the view, as its own: what the action starts, timers and
        // effects, ends with the view.
        queue_lifecycle_action(move || {
            // Removed before it got to appear. With a scope, `ScopeRef::run` ends it as well; this
            // is for a view that was made outside any scope.
            if appearing.gone.get() {
                return;
            }

            appearing.appeared.set(true);

            let appear = appearing.appear.borrow().clone();

            if let Some(appear) = appear {
                match &scope {
                    Some(scope) => {
                        scope.run(|| appear());
                    }
                    None => appear(),
                }
            }
        });

        // The scope ends when the view is gone: the action waits for the end of the update, and is
        // not run while the scope is torn down.
        on_scope_end(move || {
            life.gone.set(true);

            let disappear = life.disappear.borrow().clone();

            if life.appeared.get()
                && let Some(disappear) = disappear
            {
                queue_lifecycle_action(move || disappear());
            }
        });

        id
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> UpdateOutcome {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Lifecycle>()) else {
            return UpdateOutcome::Failed;
        };

        let Some(life) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<Life>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        match self
            .content
            .update_outcome(&old.content, id, depth + 1, context)
        {
            UpdateOutcome::Updated => {
                *life.appear.borrow_mut() = self.appear.clone();
                *life.disappear.borrow_mut() = self.disappear.clone();

                UpdateOutcome::Updated
            }
            UpdateOutcome::Replaced(made) => {
                *life.appear.borrow_mut() = self.appear.clone();
                *life.disappear.borrow_mut() = self.disappear.clone();
                context.tree().add_component(made, life);

                UpdateOutcome::Replaced(made)
            }
            UpdateOutcome::Failed => UpdateOutcome::Failed,
        }
    }
}

struct OnChangeNode<T: Clone + PartialEq + 'static> {
    content: View,
    value: Prop<T>,
    action: Rc<dyn Fn(T, T)>,
    options: OnChangeOptions,
}

struct OnChangeSlot<T: 'static> {
    value: RefCell<Prop<T>>,
    environment: RefCell<EnvironmentValues>,
    action: RefCell<Rc<dyn Fn(T, T)>>,
    previous: RefCell<Option<T>>,
    swapped: State<u64>,
}

impl<T: Clone + PartialEq + 'static> ViewNode for OnChangeNode<T> {
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = self.content.lower(context);
        let slot = Rc::new(OnChangeSlot {
            value: RefCell::new(self.value.clone()),
            environment: RefCell::new(context.environment().clone()),
            action: RefCell::new(self.action.clone()),
            previous: RefCell::new(None),
            swapped: State::new(0),
        });

        context.tree().add_component(id, slot.clone());

        let initial = self.options.initial;
        let watching = slot;

        effect(move || {
            watching.swapped.get();

            let (prop, env) = (
                watching.value.borrow().clone(),
                watching.environment.borrow().clone(),
            );
            let current = prop.get(&env);
            let fire = {
                let mut previous = watching.previous.borrow_mut();

                match previous.as_ref() {
                    None => {
                        *previous = Some(current.clone());
                        initial.then(|| (current.clone(), current))
                    }
                    Some(old) if *old != current => {
                        let old = previous.replace(current.clone()).expect("checked Some");

                        Some((old, current))
                    }
                    Some(_) => None,
                }
            };

            if let Some((old, new)) = fire {
                let action = watching.action.borrow().clone();

                untrack(|| action(old, new));
            }
        });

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
            .and_then(|old| old.downcast_ref::<OnChangeNode<T>>())
        else {
            return UpdateOutcome::Failed;
        };

        let Some(slot) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<OnChangeSlot<T>>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        let outcome = self
            .content
            .update_outcome(&old.content, id, depth + 1, context);
        let target = match outcome {
            UpdateOutcome::Updated => id,
            UpdateOutcome::Replaced(made) => made,
            UpdateOutcome::Failed => return UpdateOutcome::Failed,
        };

        *slot.action.borrow_mut() = self.action.clone();
        *slot.value.borrow_mut() = self.value.clone();
        *slot.environment.borrow_mut() = context.environment().clone();

        if self.value != old.value || self.value.needs_environment() {
            slot.swapped.set(slot.swapped.peek() + 1);
        }

        if matches!(outcome, UpdateOutcome::Replaced(_)) {
            context.tree().add_component(target, slot);
        }

        outcome
    }
}

/// Actions for when a view appears, goes, observes value changes, runs scoped tasks, or resets its
/// identity.
#[crate::dot_helpers]
pub trait LifecycleExt: IntoView + Sized {
    /// Runs `action` after the update that added the view, before that update is drawn, as the
    /// view's own: timers and effects it starts end with the view. For a view in an `If` or a
    /// `ForEach` it is the time the branch or item is made, and for one in a lazy stack the time the
    /// stack builds it as it scrolls near.
    fn on_appear(self, action: impl FnMut() + 'static) -> View {
        View::new(Lifecycle {
            content: self.into_view(),
            appear: Some(callback::action(action)),
            disappear: None,
        })
    }

    /// Runs `action` once the view is gone: when its branch or item ended, or its window closed.
    /// Only for a view that appeared: one removed before its `on_appear` ran does neither.
    fn on_disappear(self, action: impl FnMut() + 'static) -> View {
        View::new(Lifecycle {
            content: self.into_view(),
            appear: None,
            disappear: Some(callback::action(action)),
        })
    }

    /// Runs `action(old, new)` on the UI thread whenever `value` changes while this view is
    /// mounted. Cleaned up automatically when the view's scope ends.
    fn on_change<V: ObservedValue>(
        self,
        value: V,
        action: impl FnMut(V::Value, V::Value) + 'static,
    ) -> View {
        self.on_change_with(value, action, |options| options)
    }

    /// Like [`on_change`](Self::on_change), with [`OnChangeOptions`] (for example `initial: true`
    /// to fire once on mount).
    fn on_change_with<V: ObservedValue>(
        self,
        value: V,
        action: impl FnMut(V::Value, V::Value) + 'static,
        options: impl FnOnce(OnChangeOptions) -> OnChangeOptions,
    ) -> View {
        let options = options(OnChangeOptions::default());

        View::new(OnChangeNode {
            content: self.into_view(),
            value: value.into_observed_prop(),
            action: callback::action_pair(action),
            options,
        })
    }

    /// Starts a view-scoped task when the view appears and cancels it automatically when the view
    /// disappears.
    fn task(self, work: impl FnMut(TaskContext) + 'static) -> View {
        View::new(TaskNode {
            content: self.into_view(),
            work: callback::action_of(work),
        })
    }

    /// Like [`task`](Self::task), cancelling the active execution and starting a new one whenever
    /// `key` changes while the view is mounted.
    fn task_id<V: ObservedValue>(self, key: V, work: impl FnMut(TaskContext) + 'static) -> View {
        View::new(TaskIdNode {
            content: self.into_view(),
            key: key.into_observed_prop(),
            work: callback::action_of(work),
        })
    }

    /// Explicitly keys this view by `key`: changing `key` tears down its scope and state, remounts
    /// it fresh, and runs any active enter/exit transitions.
    fn id<V: ObservedValue>(self, key: V) -> View {
        View::new(IdNode {
            content: self.into_view(),
            key: key.into_observed_prop(),
        })
    }
}

impl<V: IntoView> LifecycleExt for V {}

//! Setting a value of the environment for a view and what is inside it.

use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::tree::ElementId;
use crate::view::update::UpdateOutcome;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_reactive::State;
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

struct EnvironmentSet {
    content: View,
    set: Rc<dyn Fn(&mut EnvironmentValues)>,
}

struct EnvironmentSetSlot {
    environment: EnvironmentValues,
}

impl ViewNode for EnvironmentSet {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let mut environment = context.environment().clone();

        (self.set)(&mut environment);

        let id = self
            .content
            .lower(&context.with_environment(environment.clone()));

        context
            .tree()
            .add_component(id, Rc::new(EnvironmentSetSlot { environment }));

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
            .and_then(|old| old.downcast_ref::<EnvironmentSet>())
        else {
            return UpdateOutcome::Failed;
        };

        // An opaque `EnvironmentModifier` can write arbitrary keys, so only update in place when
        // the modifier closure itself is unchanged.
        if !Rc::ptr_eq(&self.set, &old.set) {
            return UpdateOutcome::Failed;
        }

        let Some(slot) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<EnvironmentSetSlot>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        let outcome = self.content.update_outcome(
            &old.content,
            id,
            depth + 1,
            &context.with_environment(slot.environment.clone()),
        );

        if let UpdateOutcome::Replaced(made) = outcome {
            context.tree().add_component(made, slot);
        }

        outcome
    }
}

struct KeyedSlot<K: EnvironmentKey> {
    value: Rc<RefCell<Prop<K::Value>>>,
    outside: Rc<RefCell<EnvironmentValues>>,
    environment: EnvironmentValues,
    swapped: State<u64>,
}

struct KeyedEnvironment<K: EnvironmentKey> {
    content: View,
    value: Prop<K::Value>,
    _key: PhantomData<K>,
}

impl<K: EnvironmentKey> ViewNode for KeyedEnvironment<K> {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let value = Rc::new(RefCell::new(self.value.clone()));
        let outside = Rc::new(RefCell::new(context.environment().clone()));
        let swapped = State::new(0_u64);

        let mut environment = context.environment().clone();
        let (read_value, read_outside) = (value.clone(), outside.clone());

        environment.set::<K>(Prop::from_fn(move || {
            swapped.get();

            let outside = read_outside.borrow();

            read_value.borrow().get(&outside)
        }));

        let id = self
            .content
            .lower(&context.with_environment(environment.clone()));
        let slot = Rc::new(KeyedSlot::<K> {
            value,
            outside,
            environment,
            swapped,
        });

        context.tree().add_component(id, slot);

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
            .and_then(|old| old.downcast_ref::<KeyedEnvironment<K>>())
        else {
            return UpdateOutcome::Failed;
        };

        let Some(slot) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<KeyedSlot<K>>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        *slot.value.borrow_mut() = self.value.clone();
        *slot.outside.borrow_mut() = context.environment().clone();
        slot.swapped.set(slot.swapped.peek() + 1);

        let outcome = self.content.update_outcome(
            &old.content,
            id,
            depth + 1,
            &context.with_environment(slot.environment.clone()),
        );

        if let UpdateOutcome::Replaced(made) = outcome {
            context.tree().add_component(made, slot);
        }

        outcome
    }
}

/// A modifier of an app's own that changes what the view and everything inside it inherit: the font,
/// the foreground and the like.
pub trait EnvironmentModifier: 'static {
    /// Sets values for everything inside, in `values`, a copy of the environment from outside the
    /// view. Called when the view is mounted.
    fn apply(&self, values: &mut EnvironmentValues);
}

#[crate::dot_helpers]

pub trait EnvironmentExt: IntoView + Sized {
    /// Applies a modifier of the app's own that changes the environment of this view.
    fn environment_modifier(self, modifier: impl EnvironmentModifier) -> View {
        View::new(EnvironmentSet {
            content: self.into_view(),
            set: Rc::new(move |environment| modifier.apply(environment)),
        })
    }

    /// Sets `K` for this view and everything inside it.
    fn environment<K: EnvironmentKey>(self, value: impl IntoProp<K::Value>) -> View {
        View::new(KeyedEnvironment::<K> {
            content: self.into_view(),
            value: value.into_prop(),
            _key: PhantomData,
        })
    }

    /// Draws this view and everything inside it in `scheme`, light or dark, whatever the views
    /// around it are in.
    fn color_scheme(self, scheme: impl IntoProp<crate::styles::theme::ColorScheme>) -> View {
        self.environment::<crate::styles::theme::ColorSchemeKey>(scheme)
    }

    /// Sets the [`Theme`](crate::Theme) for this view and everything inside it.
    fn theme(self, theme: impl IntoProp<crate::styles::theme::Theme>) -> View {
        self.environment::<crate::styles::theme::ThemeKey>(theme)
    }
}

impl<V: IntoView> EnvironmentExt for V {}

//! What `elg!` expands to. An element `Name(a, b, key: v) { children }` becomes
//!
//! ```ignore
//! Name::elg_new((a, b)).key(v).elg_children(vec![...])
//! ```
//!
//! so any type can be an element: implement [`ElgNew`] for its positional arguments (one impl per
//! overload, by tuple), builder methods for its named arguments, and [`ElgChildren`] if it takes a
//! trailing block. A block that starts with `item in` calls an inherent `elg_content(move |item|
//! ...)` method instead (`ForEach`).
//!
//! A block after a parenthesised expression takes the same trait if the expression is an element. If it is a
//! [`ContainerLayout`](elg_ui::ContainerLayout) of the app's, `(MyLayout { .. }) { children }` arranges the
//! views of the block with it; `(Cached(MyLayout { .. })) { children }` does so for a
//! [`CachedLayout`](elg_ui::CachedLayout) (see `layout.rs`).

use elg_reactive::{Binding, Computed, State};
use elg_ui::{ForEach, If, IntoLabel, IntoProp, IntoView, Prop, Text, VStack, View};
use std::rc::Rc;

/// Makes an element from its positional arguments, as a tuple.
pub trait ElgNew<Args> {
    type Out;

    fn elg_new(args: Args) -> Self::Out;
}

/// Takes the views of an element's trailing block.
pub trait ElgChildren {
    type Out;

    fn elg_children(self, children: Vec<View>) -> Self::Out;
}

/// `"Count: {count}"` in `elg!`: text that formats again when state it reads changes. It is a
/// reactive string where Elegance takes one (`Text`, accessibility labels), a reactive text as a
/// control's label, and formatted once where a plain `String` is needed.
pub struct Interpolated<F>(pub F);

impl<F: Fn() -> String + 'static> IntoProp<String> for Interpolated<F> {
    fn into_prop(self) -> Prop<String> {
        Prop::from_fn(self.0)
    }
}

impl<F: Fn() -> String + 'static> IntoProp<elg_ui::ItemKey> for Interpolated<F> {
    fn into_prop(self) -> Prop<elg_ui::ItemKey> {
        Prop::from_fn(move || elg_ui::ItemKey::Text((self.0)()))
    }
}

impl<F: Fn() -> String + 'static> IntoLabel for Interpolated<F> {
    fn into_label(self) -> View {
        Text::new(self).into_view()
    }
}

impl<F: Fn() -> String> From<Interpolated<F>> for String {
    fn from(text: Interpolated<F>) -> String {
        (text.0)()
    }
}

/// `"{size.0}"` in `elg!`: reads `size` by reference, through `with` (a tracked read) when it is
/// reactive. `(&Reader(&size)).elg_with(...)` picks [`ReadReactive`] for `State`, `Computed` and
/// `Binding`, and falls back to [`ReadPlain`] for any other value (autoref specialization).
pub struct Reader<'a, T: ?Sized>(pub &'a T);

pub trait ReadReactive {
    type Value;

    fn elg_with<R>(&self, f: impl FnOnce(&Self::Value) -> R) -> R;
}

impl<T: 'static> ReadReactive for Reader<'_, State<T>> {
    type Value = T;

    fn elg_with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        self.0.with(f)
    }
}

impl<T: 'static> ReadReactive for Reader<'_, Computed<T>> {
    type Value = T;

    fn elg_with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        self.0.with(f)
    }
}

impl<T: Clone + 'static> ReadReactive for Reader<'_, Binding<T>> {
    type Value = T;

    fn elg_with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.0.get())
    }
}

pub trait ReadPlain {
    type Value: ?Sized;

    fn elg_with<R>(&self, f: impl FnOnce(&Self::Value) -> R) -> R;
}

impl<T: ?Sized> ReadPlain for &Reader<'_, T> {
    type Value = T;

    fn elg_with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(self.0)
    }
}

/// A required `#[component]` prop that has not been set.
#[derive(Clone, Copy, Debug)]
pub struct Missing;

/// `if cond { a } else { b }` in `elg!`: shows `then_view` while `condition` holds.
pub fn if_view(
    condition: impl IntoProp<bool>,
    then_view: impl IntoView,
    else_view: impl IntoView,
) -> View {
    If::new(condition, then_view)
        .otherwise(else_view)
        .into_view()
}

/// `match value { pattern => view, ... }` in `elg!`: shows the view for the current value. When the
/// value changes, the old view (and state created in it) is removed and `arms` builds the new one,
/// as a `ForEach` of one item does.
pub fn match_view<T, V>(value: impl Fn() -> T + 'static, arms: impl Fn(&T) -> V + 'static) -> View
where
    T: Clone + PartialEq + 'static,
    V: IntoView,
{
    let state: Rc<std::cell::RefCell<Option<(T, u64)>>> = Rc::default();
    let items: Prop<Vec<(u64, T)>> = Prop::from_fn(move || {
        let current = value();
        let mut slot = state.borrow_mut();
        let generation = match slot.as_mut() {
            Some((last, generation)) if *last == current => *generation,
            Some((last, generation)) => {
                *last = current.clone();
                *generation = generation.wrapping_add(1);
                *generation
            }
            None => {
                *slot = Some((current.clone(), 0));
                0
            }
        };

        vec![(generation, current)]
    });
    let arms = Rc::new(arms);

    ForEach::new(
        items,
        |(generation, _)| *generation,
        move |(_, item): &(u64, T)| arms(item).into_view(),
    )
    .into_view()
}

/// One view from a block's children: the view itself, or a column of several.
pub fn single(mut children: Vec<View>) -> View {
    match children.len() {
        0 => View::empty(),
        1 => children.remove(0),
        _ => VStack::new().children(children).into_view(),
    }
}

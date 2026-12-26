//! The views as elements of `elg!`: how each is made from the positional arguments of the DSL, and
//! what its trailing block is.

use crate::dsl::{ElgChildren, ElgNew};
use elg_reactive::{Binding, Computed, State};
use elg_ui::{
    Button, ForEach, GeometryProxy, GeometryReader, Grid, GridRow, HFlow, HStack, IntoItemKey,
    IntoLabel, IntoProp, IntoView, LayoutAxes, Prop, Rectangle, RunStyle, Spacer, StyledText, Text,
    TextRun, VFlow, VStack, View, ViewThatFits, ZStack,
};
use std::rc::Rc;

impl<S: IntoProp<String>> ElgNew<(S,)> for Text {
    type Out = Text;

    fn elg_new((content,): (S,)) -> Text {
        Text::new(content)
    }
}

/// `StyledText([TextRun::new("a"), "b"])` of the DSL: runs, each a [`TextRun`] or a string.
impl<R, I> ElgNew<(R,)> for StyledText
where
    R: IntoIterator<Item = I>,
    I: Into<TextRun>,
{
    type Out = StyledText;

    fn elg_new((runs,): (R,)) -> StyledText {
        StyledText::new(runs)
    }
}

/// `TextRun("text", style: .., on_tap: ..)` of the DSL, where it is an element of a block.
impl<S: Into<String>> ElgNew<(S,)> for TextRun {
    type Out = TextRun;

    fn elg_new((text,): (S,)) -> TextRun {
        TextRun::new(text)
    }
}

impl ElgNew<()> for RunStyle {
    type Out = RunStyle;

    fn elg_new((): ()) -> RunStyle {
        RunStyle::new()
    }
}

/// `Button(action: save) { Label("Save", "floppy-disk") }`: the label and the action are named
/// arguments or the block.
impl ElgNew<()> for Button {
    type Out = Button;

    fn elg_new((): ()) -> Button {
        Button::default()
    }
}

impl crate::dsl::ElgChildren for Button {
    type Out = Button;

    fn elg_children(self, children: Vec<elg_ui::View>) -> Button {
        self.label(crate::dsl::single(children))
    }
}

impl<L: IntoLabel, F: FnMut() + 'static> ElgNew<(L, F)> for Button {
    type Out = Button;

    fn elg_new((label, action): (L, F)) -> Button {
        Button::new(label, action)
    }
}

impl ElgNew<()> for Spacer {
    type Out = Spacer;

    fn elg_new((): ()) -> Spacer {
        Spacer::new()
    }
}

impl ElgNew<()> for Rectangle {
    type Out = Rectangle;

    fn elg_new((): ()) -> Rectangle {
        Rectangle
    }
}

macro_rules! container_views {
    ($($container:ident),*) => {$(
        impl ElgNew<()> for $container {
            type Out = $container;

            fn elg_new((): ()) -> $container {
                $container::new()
            }
        }

        impl ElgChildren for $container {
            type Out = $container;

            fn elg_children(self, children: Vec<View>) -> $container {
                self.children(children)
            }
        }
    )*};
}

container_views!(
    VStack,
    HStack,
    ZStack,
    HFlow,
    VFlow,
    Grid,
    GridRow,
    ViewThatFits
);

/// `ViewThatFits(.horizontal) { ... }` of the DSL: constrained to the given axes.
impl<A: Into<LayoutAxes>> ElgNew<(A,)> for ViewThatFits {
    type Out = ViewThatFits;

    fn elg_new((axes,): (A,)) -> ViewThatFits {
        ViewThatFits::in_axes(axes)
    }
}

/// `GeometryReader { geo in ... }` of the DSL, before its content block is given.
pub struct GeometryReaderBuilder {
    _private: (),
}

impl ElgNew<()> for GeometryReader {
    type Out = GeometryReaderBuilder;

    fn elg_new((): ()) -> GeometryReaderBuilder {
        GeometryReaderBuilder { _private: () }
    }
}

impl GeometryReaderBuilder {
    /// The view built from the reader's reactive [`GeometryProxy`].
    pub fn elg_content<V: IntoView>(
        self,
        content: impl Fn(GeometryProxy) -> V + 'static,
    ) -> GeometryReader {
        GeometryReader::new(content)
    }
}

/// `GeometryReader(|geo| ...)` of the DSL: direct closure form.
impl<F: Fn(GeometryProxy) -> V + 'static, V: IntoView> ElgNew<(F,)> for GeometryReader {
    type Out = GeometryReader;

    fn elg_new((content,): (F,)) -> GeometryReader {
        GeometryReader::new(content)
    }
}

/// Makes a view of the children of a block that takes exactly one.
#[allow(dead_code)]
fn only(children: Vec<View>) -> View {
    crate::dsl::single(children).into_view()
}

/// What a `ForEach` of the DSL takes its items from, and the type of them.
pub trait IntoItems {
    type Item: Clone + PartialEq + 'static;

    fn into_items(self) -> Prop<Vec<Self::Item>>;
}

impl<T: Clone + PartialEq + 'static> IntoItems for Vec<T> {
    type Item = T;

    fn into_items(self) -> Prop<Vec<T>> {
        Prop::Value(self)
    }
}

impl<T: Clone + PartialEq + 'static> IntoItems for State<Vec<T>> {
    type Item = T;

    fn into_items(self) -> Prop<Vec<T>> {
        self.into_prop()
    }
}

impl<T: Clone + PartialEq + 'static> IntoItems for Computed<Vec<T>> {
    type Item = T;

    fn into_items(self) -> Prop<Vec<T>> {
        self.into_prop()
    }
}

impl<T: Clone + PartialEq + 'static> IntoItems for Binding<Vec<T>> {
    type Item = T;

    fn into_items(self) -> Prop<Vec<T>> {
        self.into_prop()
    }
}

impl<T: Clone + PartialEq + 'static> IntoItems for Prop<Vec<T>> {
    type Item = T;

    fn into_items(self) -> Prop<Vec<T>> {
        self
    }
}

/// `ForEach(items)` of the DSL, before it is told what names an item.
pub struct ForEachItems<T: 'static> {
    items: Prop<Vec<T>>,
}

/// `ForEach(items, id: ...)`, before it is told what is made of an item.
pub struct ForEachKeyed<T: 'static, K> {
    items: Prop<Vec<T>>,
    key: Rc<dyn Fn(&T) -> K>,
}

impl<I: IntoItems> ElgNew<(I,)> for ForEach {
    type Out = ForEachItems<I::Item>;

    fn elg_new((items,): (I,)) -> Self::Out {
        ForEachItems {
            items: items.into_items(),
        }
    }
}

impl<T: Clone + PartialEq + 'static> ForEachItems<T> {
    /// What names an item among the others: a number or a text.
    pub fn id<K: IntoItemKey>(self, key: impl Fn(&T) -> K + 'static) -> ForEachKeyed<T, K> {
        ForEachKeyed {
            items: self.items,
            key: Rc::new(key),
        }
    }
}

impl<T: Clone + PartialEq + 'static, K: IntoItemKey + 'static> ForEachKeyed<T, K> {
    /// The view of an item, from the block of the DSL: `ForEach(xs, id: ...) { x in ... }`.
    pub fn elg_content<V: IntoView>(self, content: impl Fn(&T) -> V + 'static) -> ForEach {
        let key = self.key;

        ForEach::new(self.items, move |item| key(item), content)
    }
}

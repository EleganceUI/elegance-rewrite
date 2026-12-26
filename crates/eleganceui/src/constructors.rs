//! The elements that are also plain functions, for where an element is an argument and not a line of
//! the block: `Button(Image("trash"), remove)`, `.overlay(Text("new"))`, `.background_in(.surface,
//! RoundedRectangle(10))`, `.content_shape(Rectangle())`. Each takes what its element takes in the DSL
//! and gives what the element gives, so the overloads of one are the overloads of the other.
//!
//! The functions have the names of the elements, which is why they are written with a capital.

#![allow(non_snake_case)]

use crate::dsl::ElgNew;

macro_rules! constructor {
    ($name:ident for $ty:ty;) => {
        pub fn $name() -> <$ty as ElgNew<()>>::Out
        where
            $ty: ElgNew<()>,
        {
            <$ty as ElgNew<()>>::elg_new(())
        }
    };
    ($name:ident for $ty:ty; $($arg:ident: $generic:ident),+) => {
        pub fn $name<$($generic),+>($($arg: $generic),+) -> <$ty as ElgNew<($($generic,)+)>>::Out
        where
            $ty: ElgNew<($($generic,)+)>,
        {
            <$ty as ElgNew<($($generic,)+)>>::elg_new(($($arg,)+))
        }
    };
}

constructor!(Rectangle for elg_ui::Rectangle;);
constructor!(Circle for elg_ui::Circle;);
constructor!(Capsule for elg_ui::Capsule;);
constructor!(Spacer for elg_ui::Spacer;);
constructor!(Separator for elg_ui::Separator;);
constructor!(EmptyView for crate::controls::EmptyView;);
constructor!(Text for elg_ui::Text; content: A);
constructor!(Image for elg_ui::Image; source: A);
constructor!(Svg for elg_ui::Svg; source: A);
constructor!(RoundedRectangle for crate::shapes::RoundedRectangle; radii: A);
constructor!(Canvas for crate::controls::Canvas; draw: A);
constructor!(Label for elg_ui::Label; title: A, icon: B);
constructor!(Submenu for elg_ui::Submenu; title: A, menu: B);
constructor!(PathShape for crate::shapes::PathShape; path: A, options: B);
constructor!(CustomShape for crate::shapes::CustomShape; path: A, fill_rule: B);

/// `If(condition, then, otherwise)`: `then` while `condition` is true and `otherwise` while it is
/// not, which is `()` for nothing. The DSL's `If(condition, then)` has no `otherwise`.
pub fn If(
    condition: impl elg_ui::IntoProp<bool>,
    then: impl elg_ui::IntoView,
    otherwise: impl elg_ui::IntoView,
) -> elg_ui::View {
    use elg_ui::IntoView;

    elg_ui::If::new(condition, then)
        .otherwise(otherwise)
        .into_view()
}

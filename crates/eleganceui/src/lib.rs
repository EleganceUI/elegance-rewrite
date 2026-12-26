//! Elegance, a declarative GPU UI framework, with a SwiftUI-style DSL.
//!
//! ```ignore
//! use eleganceui::prelude::*;
//!
//! #[component]
//! fn Counter() -> impl IntoView {
//!     let mut count = State::new(0);
//!
//!     elg! {
//!         VStack(spacing: 16) {
//!             Text("{count}").font(.large_title)
//!             Button("+", move || count += 1)
//!         }
//!     }
//! }
//! ```
//!
//! # The `elg!` DSL
//!
//! | DSL | Means |
//! |---|---|
//! | `Name(a, b)` | `Name::elg_new((a, b))`: an element; overloads are tuple impls of [`dsl::ElgNew`] |
//! | `Name(a, key: v)` | the same, then the builder call `.key(v)` |
//! | `Name { ... }` | its children (a stack's views, a button's label, ...) |
//! | `ForEach(xs, id: \|x\| x.id) { x in ... }` | a content closure for each item |
//! | `if cond { ... } else { ... }` | a reactive `If` |
//! | `match value { pat => View(), ... }` | the view for the current value, rebuilt when it changes |
//! | `.leading`, `.accent`, `.bold` | [`dot`] shorthand, converted to the parameter's type |
//! | `"{count} left"` | a reactive string: `move \|\| format!("{count} left")` |
//! | `{ expr }` | any Rust value that is [`IntoView`] |

// The macros name this crate as `::eleganceui`, which inside it is this.
extern crate self as eleganceui;

/// An image compiled into the program from the `assets/` folder of the crate that calls this:
/// `Image(asset!("images/logo.png"))`, with the path relative to `<crate>/assets/`. The bytes are in the
/// program, so it works wherever the app is run from (the app, a preview, an installed copy), unlike a
/// relative file path, which is resolved against the current directory. A file that is not there is an
/// error when the program is built, and a change to it builds the program again. An embedded image is not
/// reloaded by `dx serve --hot-patch`.
#[macro_export]
macro_rules! asset {
    ($path:literal) => {
        $crate::__private::ImageSource::data(
            &::std::include_bytes!(::std::concat!(
                ::std::env!("CARGO_MANIFEST_DIR"),
                "/assets/",
                $path
            ))[..],
        )
    };
}

pub mod app;
mod constructors;
mod controls;
pub mod dot;
pub mod dsl;
mod elements;
mod images;
mod layout;
pub mod prelude;
mod shapes;

/// The system's dialogs, notifications, badge and tray icon, as `eleganceui::desktop::TrayMenuItem`. What
/// a platform implements (`DesktopBackend` and its parts) is not for apps, and is not here.
pub mod desktop {
    pub use elg_platform::desktop::{
        ChooseFolderOptions, FileFilter, Notification, OpenFilesOptions, ProgressState,
        SaveFileOptions, TrayIcon, TrayIconOptions, TrayMenuItem, choose_files, choose_folders,
        choose_save_file, notify, open_path, open_url, read_file, reveal_in_file_manager,
        set_badge, set_progress,
    };
}

// What the prelude has is also at the root, as `eleganceui::Size`.
pub use prelude::*;

/// The version of the library, as `major.minor.patch`.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub use eleganceui_macros::{DotValues, component, elg, elg_builder};
pub use elg_core::Os;
pub use elg_ui::{IntoProp, IntoView, Prop, View};

/// Where the macros find `Prop` and `IntoProp`.
pub mod prop {
    pub use elg_ui::{IntoProp, Prop};
}

/// What the expansions of the macros name. Not for use.
#[doc(hidden)]
pub mod __private {
    pub use crate::dsl::{
        ElgChildren, ElgNew, Interpolated, Missing, ReadPlain, ReadReactive, Reader, if_view,
        match_view, single,
    };
    pub use crate::layout::{ChildrenOfElement, ChildrenOfLayout, LayoutArg};
    pub use elg_ui::{Component, ImageSource, IntoView, View};

    /// The modifier methods of every extension trait, so `elg!` can call them as methods.
    pub mod traits {
        pub use elg_ui::{
            AccessibilityExt as _, AlertExt as _, BackdropExt as _, ButtonExt as _,
            CheckboxExt as _, ColorPickerExt as _, ComboBoxExt as _, ContextMenuExt as _,
            DecorationExt as _, DisclosureGroupExt as _, DraggableExt as _,
            DropDestinationExt as _, DropExt as _, EffectsExt as _, EnvironmentExt as _,
            EventExt as _, FloatingContainerExt as _, FloatingExt as _, FocusExt as _,
            FontExt as _, GridExt as _, ImplicitAnimationExt as _, KeyframeAnimatorExt as _,
            LayoutAnimationExt as _, LayoutValueExt as _, LifecycleExt as _, LinkExt as _,
            MenuStyleExt as _, ModifierProtocolsExt as _, NavigationStackStyleExt as _,
            NumberInputExt as _, PaneExt as _, PickerExt as _, PopoverExt as _, ProgressExt as _,
            RangeSliderExt as _, RowStyleExt as _, SelectionExt as _, ShapeExt as _, SheetExt as _,
            SizeObserverExt as _, SliderExt as _, StepperExt as _, TabViewExt as _, TableExt as _,
            TextExt as _, TextFieldExt as _, TintExt as _, ToggleExt as _, TokensExt as _,
            TooltipExt as _, TransitionExt as _, ViewExt as _, ViewModifierExt as _,
        };
    }

    /// Two values of a prop of a component, which `#[component]` compares for `Component::same_as`: by `==` where
    /// their type has it (`SameByEq`), and as not the same where it has not (`SameNever`, which method lookup comes to
    /// only then, as it takes one more reference).
    pub struct Same<'a, T>(pub &'a T, pub &'a T);

    pub trait SameByEq {
        fn same(&self) -> bool;
    }

    impl<T: PartialEq> SameByEq for Same<'_, T> {
        fn same(&self) -> bool {
            self.0 == self.1
        }
    }

    pub trait SameNever {
        fn same(&self) -> bool;
    }

    impl<T> SameNever for &Same<'_, T> {
        fn same(&self) -> bool {
            false
        }
    }

    /// A `.name` shorthand's value, a clone of its namespace field. A function rather than
    /// `Clone::clone` in the expansion, which clippy flags as `clone_on_copy` in user code.
    #[inline]
    pub fn dot_value<T: Clone>(value: &T) -> T {
        value.clone()
    }
}

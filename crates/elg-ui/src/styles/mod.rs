//! Semantic themes ([`theme::Theme`], [`theme::ThemeColors`], [`theme::BlurTokens`]),
//! design tokens ([`tokens::Tokens`], [`tokens::TokenSet`]), and the styling contract shared by
//! built-in and external component styles.
//!
//! Style traits follow a uniform pattern:
//! - Each styleable control defines a `*Style` trait, a cloneable `*Configuration` carrying its
//!   sub-views and tracked reactive state readers, an `Any*Style` wrapper, a `*StyleKey`
//!   environment key, and a `.*_style(...)` view modifier (with [`crate::MenuBarStyle`] set at the
//!   app level via `App::menu_bar_style` or `MenuBar::set_style`).
//! - `make_body` (or `make_track`/`make_fill`/`make_thumb` for sliders) is called once per control
//!   mount with the control's environment active; dynamic visual state is read inside reactive
//!   [`Prop`](crate::Prop) closures so only affected properties update when state changes.

pub(crate) mod theme;
pub(crate) mod tokens;

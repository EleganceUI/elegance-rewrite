//! Reactive arguments: a plain value, or anything that produces one.

use crate::environment::EnvironmentValues;
use crate::events::{HoverDelay, PointerStyle};
use crate::styles::theme::{ColorScheme, Theme, ThemeColor};
use crate::styles::tokens::TokenSet;
use crate::text::font::{Font, Weight};
use elg_geometry::{CornerRadii, EdgeInsets, Size, Transform2D};
use elg_paint::{
    AngularGradient, BackdropFill, Color, EllipticalGradient, LinearGradient, RadialGradient,
    ShapeStyle,
};
use elg_reactive::{Binding, Computed, Signal, State};
use elg_text::{FontFeature, TextAlignment, TruncationMode};
use std::rc::Rc;

/// A value a view takes that may change: a plain value, a closure, a state, or a closure that needs
/// the environment where the value is used.
///
/// A reactive prop becomes one effect that updates one property of one element, so only that
/// property changes when the state it reads does.
pub enum Prop<T: 'static> {
    /// A plain value.
    Value(T),
    /// Read each time the value is needed, as a tracked read.
    Reactive(Rc<dyn Fn() -> T>),
    /// Read in the environment where the prop is used, as a tracked read.
    FromEnvironment(Rc<dyn Fn(&EnvironmentValues) -> T>),
}

impl<T: std::fmt::Debug + 'static> std::fmt::Debug for Prop<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Value(value) => f.debug_tuple("Value").field(value).finish(),
            Self::Reactive(_) => f.write_str("Reactive(..)"),
            Self::FromEnvironment(_) => f.write_str("FromEnvironment(..)"),
        }
    }
}

impl<T: Clone + 'static> Clone for Prop<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Value(value) => Self::Value(value.clone()),
            Self::Reactive(function) => Self::Reactive(function.clone()),
            Self::FromEnvironment(function) => Self::FromEnvironment(function.clone()),
        }
    }
}

/// Plain values are equal where they are; a prop that is read is equal only to itself (a clone of it), as what it
/// reads is not known.
impl<T: PartialEq + 'static> PartialEq for Prop<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Value(one), Self::Value(other)) => one == other,
            (Self::Reactive(one), Self::Reactive(other)) => Rc::ptr_eq(one, other),
            (Self::FromEnvironment(one), Self::FromEnvironment(other)) => Rc::ptr_eq(one, other),
            _ => false,
        }
    }
}

impl<T: 'static> Prop<T> {
    /// A prop that is read by calling `function`, which is a tracked read.
    pub fn from_fn(function: impl Fn() -> T + 'static) -> Self {
        Self::Reactive(Rc::new(function))
    }

    /// A prop that is read by calling `function` with the environment where it is used.
    pub fn from_environment(function: impl Fn(&EnvironmentValues) -> T + 'static) -> Self {
        Self::FromEnvironment(Rc::new(function))
    }

    /// Whether the value can change: anything but a plain value.
    pub fn is_reactive(&self) -> bool {
        !matches!(self, Self::Value(_))
    }

    /// Whether the value depends on the environment it is used in.
    pub fn needs_environment(&self) -> bool {
        matches!(self, Self::FromEnvironment(_))
    }

    /// The value if it is a plain one.
    pub fn static_value(&self) -> Option<&T> {
        match self {
            Self::Value(value) => Some(value),
            _ => None,
        }
    }
}

impl<T: Clone + 'static> Prop<T> {
    /// The current value, read in `environment`. A tracked read for a reactive prop.
    pub fn get(&self, environment: &EnvironmentValues) -> T {
        match self {
            Self::Value(value) => value.clone(),
            Self::Reactive(function) => function(),
            Self::FromEnvironment(function) => function(environment),
        }
    }

    /// The current value of a prop that needs no environment; `None` for one that does.
    pub fn try_get(&self) -> Option<T> {
        match self {
            Self::Value(value) => Some(value.clone()),
            Self::Reactive(function) => Some(function()),
            Self::FromEnvironment(_) => None,
        }
    }

    /// A prop that reads its value in `environment` as it is now, which no longer needs one. Other
    /// props are copied as they are.
    pub fn resolved_in(&self, environment: &EnvironmentValues) -> Self {
        match self {
            Self::FromEnvironment(function) => {
                let function = function.clone();
                let environment = environment.clone();

                Self::from_fn(move || function(&environment))
            }
            other => other.clone(),
        }
    }
}

/// What a view takes for a value of type `T`: the value itself, a [`Prop`], a state or anything else
/// that reads as one.
pub trait IntoProp<T: 'static> {
    fn into_prop(self) -> Prop<T>;
}

impl<T: 'static> IntoProp<T> for T {
    fn into_prop(self) -> Prop<T> {
        Prop::Value(self)
    }
}

impl<T: 'static> IntoProp<T> for Prop<T> {
    fn into_prop(self) -> Prop<T> {
        self
    }
}

impl<T: Clone + 'static> IntoProp<T> for State<T> {
    fn into_prop(self) -> Prop<T> {
        Prop::from_fn(move || self.get())
    }
}

impl<T: Clone + 'static> IntoProp<T> for Computed<T> {
    fn into_prop(self) -> Prop<T> {
        Prop::from_fn(move || self.get())
    }
}

impl<T: 'static> IntoProp<T> for Binding<T> {
    fn into_prop(self) -> Prop<T> {
        Prop::from_fn(move || self.get())
    }
}

impl<T: 'static> IntoProp<T> for Signal<T> {
    fn into_prop(self) -> Prop<T> {
        Prop::from_fn(move || self.get())
    }
}

/// Lets closures stand for props of the listed types. A blanket impl for every closure would clash
/// with the one for values, and impls of this trait can only be made where it is defined, so each
/// type that views take as a prop is listed here.
macro_rules! closure_props {
    ($($t:ty),* $(,)?) => {$(
        impl<F: Fn() -> $t + 'static> IntoProp<$t> for F {
            fn into_prop(self) -> Prop<$t> {
                Prop::from_fn(self)
            }
        }
    )*};
}

closure_props!(
    bool,
    f32,
    f64,
    i32,
    i64,
    u32,
    usize,
    Size,
    Font,
    Weight,
    FontFeature,
    Vec<FontFeature>,
    TextAlignment,
    TruncationMode,
    EdgeInsets,
    ColorScheme,
    Theme,
    HoverDelay,
    PointerStyle,
    TokenSet,
    Transform2D,
    Option<f32>,
);

/// A closure that returns anything that is text: `Text(move || if on { "on" } else { "off" })`.
impl<F: Fn() -> R + 'static, R: Into<String>> IntoProp<String> for F {
    fn into_prop(self) -> Prop<String> {
        Prop::from_fn(move || self().into())
    }
}

/// A value that becomes a colour in an environment: a [`Color`], a [`ThemeColor`], or a marker of
/// the DSL such as `.accent`.
pub trait ResolveColor: 'static {
    fn resolve(self, environment: &EnvironmentValues) -> Color;
}

impl ResolveColor for Color {
    fn resolve(self, _: &EnvironmentValues) -> Color {
        self
    }
}

impl ResolveColor for ThemeColor {
    fn resolve(self, environment: &EnvironmentValues) -> Color {
        environment.color(self)
    }
}

/// A value that becomes a shape style in an environment: a colour, a theme colour, a gradient or
/// a backdrop.
pub trait ResolveStyle: 'static {
    fn resolve_style(self, environment: &EnvironmentValues) -> ShapeStyle;
}

impl ResolveStyle for ShapeStyle {
    fn resolve_style(self, _: &EnvironmentValues) -> ShapeStyle {
        self
    }
}

impl ResolveStyle for Color {
    fn resolve_style(self, _: &EnvironmentValues) -> ShapeStyle {
        ShapeStyle::Color(self)
    }
}

impl ResolveStyle for ThemeColor {
    fn resolve_style(self, environment: &EnvironmentValues) -> ShapeStyle {
        ShapeStyle::Color(environment.color(self))
    }
}

macro_rules! gradient_styles {
    ($($type:ty => $variant:ident),* $(,)?) => {$(
        impl ResolveStyle for $type {
            fn resolve_style(self, _: &EnvironmentValues) -> ShapeStyle {
                ShapeStyle::$variant(self)
            }
        }

        impl IntoProp<ShapeStyle> for $type {
            fn into_prop(self) -> Prop<ShapeStyle> {
                Prop::Value(ShapeStyle::$variant(self))
            }
        }
    )*};
}

gradient_styles!(
    LinearGradient => Linear,
    RadialGradient => Radial,
    EllipticalGradient => Elliptical,
    AngularGradient => Angular,
    BackdropFill => Backdrop,
);

/// Closures may return theme colours, so those of colours and styles read in the environment.
impl<F: Fn() -> R + 'static, R: ResolveColor> IntoProp<Color> for F {
    fn into_prop(self) -> Prop<Color> {
        Prop::from_environment(move |environment| self().resolve(environment))
    }
}

impl<F: Fn() -> R + 'static, R: ResolveStyle> IntoProp<ShapeStyle> for F {
    fn into_prop(self) -> Prop<ShapeStyle> {
        Prop::from_environment(move |environment| self().resolve_style(environment))
    }
}

impl IntoProp<ShapeStyle> for State<Color> {
    fn into_prop(self) -> Prop<ShapeStyle> {
        Prop::from_fn(move || ShapeStyle::Color(self.get()))
    }
}

impl IntoProp<ShapeStyle> for Color {
    fn into_prop(self) -> Prop<ShapeStyle> {
        Prop::Value(ShapeStyle::Color(self))
    }
}

impl IntoProp<String> for &str {
    fn into_prop(self) -> Prop<String> {
        Prop::Value(self.to_owned())
    }
}

impl IntoProp<String> for &String {
    fn into_prop(self) -> Prop<String> {
        Prop::Value(self.clone())
    }
}

impl IntoProp<String> for std::borrow::Cow<'_, str> {
    fn into_prop(self) -> Prop<String> {
        Prop::Value(self.into_owned())
    }
}

// Numbers as lengths and sizes, and bounds and steps of number inputs (f64).
macro_rules! number_props {
    ($($t:ty),*) => {$(
        impl IntoProp<f32> for $t {
            fn into_prop(self) -> Prop<f32> {
                Prop::Value(self as f32)
            }
        }
    )*};
}

number_props!(f64, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

macro_rules! double_props {
    ($($t:ty),*) => {$(
        impl IntoProp<f64> for $t {
            fn into_prop(self) -> Prop<f64> {
                Prop::Value(self as f64)
            }
        }
    )*};
}

double_props!(f32, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

// A known fraction: `Progress(0.4)`.
macro_rules! fraction_props {
    ($($t:ty),*) => {$(
        impl IntoProp<Option<f32>> for $t {
            fn into_prop(self) -> Prop<Option<f32>> {
                Prop::Value(Some(self as f32))
            }
        }
    )*};
}

fraction_props!(f32, f64);

impl IntoProp<EdgeInsets> for f32 {
    fn into_prop(self) -> Prop<EdgeInsets> {
        Prop::Value(EdgeInsets::all(self))
    }
}

/// What is a rounding of the corners of a rectangle: one radius for all of them, or the radius of
/// each.
pub trait IntoRadii {
    fn into_radii(self) -> CornerRadii;
}

impl IntoRadii for CornerRadii {
    fn into_radii(self) -> CornerRadii {
        self
    }
}

macro_rules! radii_of_numbers {
    ($($t:ty),*) => {$(
        impl IntoRadii for $t {
            fn into_radii(self) -> CornerRadii {
                CornerRadii::all(self as f32)
            }
        }

        impl IntoProp<CornerRadii> for $t {
            fn into_prop(self) -> Prop<CornerRadii> {
                Prop::Value(CornerRadii::all(self as f32))
            }
        }
    )*};
}

radii_of_numbers!(f32, f64, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl IntoProp<CornerRadii> for Prop<f32> {
    fn into_prop(self) -> Prop<CornerRadii> {
        match self {
            Prop::Value(radius) => Prop::Value(CornerRadii::all(radius)),
            Prop::Reactive(function) => Prop::from_fn(move || CornerRadii::all(function())),
            Prop::FromEnvironment(function) => {
                Prop::from_environment(move |environment| CornerRadii::all(function(environment)))
            }
        }
    }
}

impl IntoProp<CornerRadii> for State<f32> {
    fn into_prop(self) -> Prop<CornerRadii> {
        Prop::from_fn(move || CornerRadii::all(self.get()))
    }
}

impl IntoProp<CornerRadii> for Computed<f32> {
    fn into_prop(self) -> Prop<CornerRadii> {
        Prop::from_fn(move || CornerRadii::all(self.get()))
    }
}

impl IntoProp<CornerRadii> for Binding<f32> {
    fn into_prop(self) -> Prop<CornerRadii> {
        Prop::from_fn(move || CornerRadii::all(self.get()))
    }
}

impl IntoProp<CornerRadii> for Signal<f32> {
    fn into_prop(self) -> Prop<CornerRadii> {
        Prop::from_fn(move || CornerRadii::all(self.get()))
    }
}

/// A closure that returns a uniform radius or per-corner [`CornerRadii`].
impl<F: Fn() -> R + 'static, R: IntoRadii> IntoProp<CornerRadii> for F {
    fn into_prop(self) -> Prop<CornerRadii> {
        Prop::from_fn(move || self().into_radii())
    }
}

/// A number of any type, as a length in points: what a view takes where a plain `12` or `12.0`
/// reads naturally, as in `VStack(spacing: 12)`.
pub trait Number: Copy {
    fn to_f32(self) -> f32;
}

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl Number for $t {
            fn to_f32(self) -> f32 {
                self as f32
            }
        }
    )*};
}

numbers!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);

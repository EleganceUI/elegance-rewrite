//! The DSL's leading-dot shorthand. `.leading` in `elg!` is a [`Dot`] named `leading`: a value
//! whose type spells the name (`Dot<(l, e, a, d, i, n, g)>`), and which converts into whatever
//! type has a value by that name (`HorizontalAlignment::Leading`, `Alignment::LEADING`, ...).
//! Because the name is in the type, any crate can add values: `#[derive(DotValues)]` on an enum
//! makes `.variant_name` work wherever that enum is expected.
//!
//! ```ignore
//! #[derive(Clone, Copy, PartialEq, DotValues)]
//! enum Density { Compact, Comfortable }
//!
//! #[component]
//! fn Row(density: Density) -> impl IntoView { ... }
//!
//! elg! { Row(density: .compact) }
//! ```
//!
//! Where a builder method's parameter type is known (`#[component]` props, `#[elg_builder]`
//! impls, and the modifiers and builders of the view layer, which `#[dot_helpers]` marks), the
//! name is a field of that type's namespace ([`DotValues`]), which also gives
//! rust-analyzer highlighting and completions. Elsewhere it converts through `Into`/`IntoProp`
//! like any value. A builder of your own that has a method of a modifier's name needs
//! `#[elg_builder]` too, or the name is looked up in the type of the modifier's parameter.
//! In a closure that returns one of several values (`if on { .accent } else { .secondary }`)
//! write the type out: `ThemeColor::Accent`.

#![allow(non_camel_case_types)]

use eleganceui_macros::dots;
use elg_animation::{Animation, KeyframeProperty, Spring, Transition};
use elg_geometry::{
    Alignment, Axis, Edges, FillRule, HorizontalAlignment, LineCap, LineJoin, StrokeAlignment,
    VerticalAlignment,
};
use elg_media::PixelFormat;
use elg_paint::{BlendMode, Color, ShapeStyle, UnitPoint};
use elg_platform::{AccessRole, Key, PointerButton, TitleBar};
use elg_ui::{
    ColorScheme, ContentMode, FloatingAlignment, FloatingBoundary, FloatingEdge, FloatingOverflow,
    Font, GesturePriority, IntoProp, PageTransition, PointerStyle, Prop, ScrollAxes,
    StrokePaintOrder, TabPlacement, TextAlignment, ThemeBlur, ThemeColor, TruncationMode, Weight,
    WindowControlsStyle,
};

/// `.name` in `elg!`: a value whose type is the name, spelled with [`chars`].
pub struct Dot<Name>(std::marker::PhantomData<fn() -> Name>);

impl<Name> Dot<Name> {
    pub const NEW: Self = Self(std::marker::PhantomData);
}

impl<Name> Clone for Dot<Name> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Name> Copy for Dot<Name> {}

impl<Name> Default for Dot<Name> {
    fn default() -> Self {
        Self::NEW
    }
}

impl<Name> PartialEq for Dot<Name> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<Name> Eq for Dot<Name> {}

impl<Name> std::hash::Hash for Dot<Name> {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
}

impl<Name> std::fmt::Debug for Dot<Name> {
    // Not `f`: the key `.f` is a name in this module.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Dot")
    }
}

/// The letters names are spelled with: `Dot<(a, b, o, v, e)>` is `.above`. Digits are `_0`..`_9`
/// and `_` is `__`.
#[doc(hidden)]
pub mod chars {
    macro_rules! chars {
        ($($c:ident)*) => {$(
            #[derive(Clone, Copy, Debug)]
            pub enum $c {}
        )*};
    }
    chars!(
        a b c d e f g h i j k l m n o p q r s t u v w x y z
        A B C D E F G H I J K L M N O P Q R S T U V W X Y Z
        _0 _1 _2 _3 _4 _5 _6 _7 _8 _9 __
    );
}

/// The values a leading dot can name where this type is expected, as fields: `.compact` in
/// `elg!` reads the field `compact` (so rust-analyzer highlights and completes it). A field holds
/// the value itself, or, for a type that takes other types' values, a [`Dot`] that converts.
/// `#[derive(DotValues)]` implements it for enums.
pub trait DotValues {
    type Values: Default;

    fn dot_values() -> Self::Values {
        Self::Values::default()
    }
}

/// The namespace lookup `elg!` does at a call site: `(&target).__elg_values(PhantomData::<L>)`
/// picks the parameter type's [`DotValues`] when it has one (this trait), and otherwise `L`, a
/// struct the call site declares holding just the names it uses as [`Dot`]s
/// ([`LocalDotValues`]). Defined once here, not per call site: nested `elg!` calls see the
/// enclosing block's items, and two call sites' traits would make the method ambiguous.
#[doc(hidden)]
pub trait TypedDotValues {
    type Values;
    fn __elg_values<L>(self, local: std::marker::PhantomData<L>) -> Self::Values;
}

impl<T: DotValues + ?Sized> TypedDotValues for &DotTarget<T> {
    type Values = T::Values;
    fn __elg_values<L>(self, _: std::marker::PhantomData<L>) -> T::Values {
        T::dot_values()
    }
}

#[doc(hidden)]
pub trait LocalDotValues {
    fn __elg_values<L: Default>(self, local: std::marker::PhantomData<L>) -> L;
}

impl<T: ?Sized> LocalDotValues for &&DotTarget<T> {
    fn __elg_values<L: Default>(self, _: std::marker::PhantomData<L>) -> L {
        L::default()
    }
}

/// An enum made with `#[derive(DotValues)]`, so a reactive `Prop` of it takes its names too.
pub trait DotEnum: DotValues {}

impl<T: DotEnum> DotValues for Prop<T> {
    type Values = T::Values;
}

pub use elg_core::dot::{DotTarget, NoDotValues};

dots! {
    // Alignment and edges.
    leading {
        HorizontalAlignment => HorizontalAlignment::Leading,
        Alignment => Alignment::LEADING,
        TextAlignment => TextAlignment::Leading,
        Edges => Edges::LEADING,
        UnitPoint => UnitPoint::LEADING,
        FloatingEdge => FloatingEdge::Leading,
        TabPlacement => TabPlacement::Leading,
    }
    center {
        HorizontalAlignment => HorizontalAlignment::Center,
        VerticalAlignment => VerticalAlignment::Center,
        Alignment => Alignment::CENTER,
        TextAlignment => TextAlignment::Center,
        UnitPoint => UnitPoint::CENTER,
        FloatingAlignment => FloatingAlignment::Center,
        StrokeAlignment => StrokeAlignment::Center,
    }
    trailing {
        HorizontalAlignment => HorizontalAlignment::Trailing,
        Alignment => Alignment::TRAILING,
        TextAlignment => TextAlignment::Trailing,
        Edges => Edges::TRAILING,
        UnitPoint => UnitPoint::TRAILING,
        FloatingEdge => FloatingEdge::Trailing,
        TabPlacement => TabPlacement::Trailing,
    }
    top {
        VerticalAlignment => VerticalAlignment::Top,
        Alignment => Alignment::TOP,
        Edges => Edges::TOP,
        UnitPoint => UnitPoint::TOP,
        FloatingEdge => FloatingEdge::Top,
        TabPlacement => TabPlacement::Top,
    }
    bottom {
        VerticalAlignment => VerticalAlignment::Bottom,
        Alignment => Alignment::BOTTOM,
        Edges => Edges::BOTTOM,
        UnitPoint => UnitPoint::BOTTOM,
        FloatingEdge => FloatingEdge::Bottom,
        TabPlacement => TabPlacement::Bottom,
    }
    first_text_baseline { VerticalAlignment => VerticalAlignment::FirstTextBaseline }
    last_text_baseline { VerticalAlignment => VerticalAlignment::LastTextBaseline }
    top_leading { Alignment => Alignment::TOP_LEADING, UnitPoint => UnitPoint::TOP_LEADING }
    top_trailing { Alignment => Alignment::TOP_TRAILING, UnitPoint => UnitPoint::TOP_TRAILING }
    bottom_leading { Alignment => Alignment::BOTTOM_LEADING, UnitPoint => UnitPoint::BOTTOM_LEADING }
    bottom_trailing { Alignment => Alignment::BOTTOM_TRAILING, UnitPoint => UnitPoint::BOTTOM_TRAILING }
    horizontal {
        Axis => Axis::Horizontal,
        Edges => Edges::HORIZONTAL,
        ScrollAxes => ScrollAxes::Horizontal,
    }
    vertical {
        Axis => Axis::Vertical,
        Edges => Edges::VERTICAL,
        ScrollAxes => ScrollAxes::Vertical,
    }
    all { Edges => Edges::ALL }
    both { ScrollAxes => ScrollAxes::Both }
    // Also a number, so a length: `.frame(max_width: .infinity)`.
    infinity { f32 => f32::INFINITY }

    // The pixel formats of a frame of video.
    bgra { PixelFormat => PixelFormat::Bgra }
    nv12 { PixelFormat => PixelFormat::Nv12 }
    yuy2 { PixelFormat => PixelFormat::Yuy2 }
    i420 { PixelFormat => PixelFormat::I420 }

    // Floating content (popovers, menus, tooltips).
    start { FloatingAlignment => FloatingAlignment::Start }
    end { FloatingAlignment => FloatingAlignment::End, Key => Key::End }
    clamp { FloatingOverflow => FloatingOverflow::Clamp }
    flip { FloatingOverflow => FloatingOverflow::Flip }
    window { FloatingBoundary => FloatingBoundary::Window, AccessRole => AccessRole::Window }
    container { FloatingBoundary => FloatingBoundary::Container }

    // Navigation stacks.
    fade { PageTransition => PageTransition::Fade }

    // Gestures, clicks, and text truncation.
    high { GesturePriority => GesturePriority::High }
    head { TruncationMode => TruncationMode::Head }
    middle {
        PointerButton => PointerButton::Middle,
        TruncationMode => TruncationMode::Middle,
    }
    tail { TruncationMode => TruncationMode::Tail }

    fit { ContentMode => ContentMode::Fit }
    fill { ContentMode => ContentMode::Fill }

    // Colours.
    background { ThemeColor => ThemeColor::Background }
    surface { ThemeColor => ThemeColor::Surface }
    surface_raised { ThemeColor => ThemeColor::SurfaceRaised }
    outline { ThemeColor => ThemeColor::Outline }
    primary { ThemeColor => ThemeColor::Primary }
    secondary { ThemeColor => ThemeColor::Secondary }
    tertiary { ThemeColor => ThemeColor::Tertiary }
    accent { ThemeColor => ThemeColor::Accent }
    on_accent { ThemeColor => ThemeColor::OnAccent }
    danger { ThemeColor => ThemeColor::Danger }
    success { ThemeColor => ThemeColor::Success }
    warning { ThemeColor => ThemeColor::Warning }
    white { Color => Color::WHITE }
    clear { Color => Color::CLEAR }
    light { ColorScheme => ColorScheme::Light, Weight => Weight::Light }
    dark { ColorScheme => ColorScheme::Dark }

    // Blur radii.
    xs { ThemeBlur => ThemeBlur::Xs }
    sm { ThemeBlur => ThemeBlur::Sm }
    md { ThemeBlur => ThemeBlur::Md }
    lg { ThemeBlur => ThemeBlur::Lg }
    xl { ThemeBlur => ThemeBlur::Xl }
    xxl { ThemeBlur => ThemeBlur::Xxl }
    xxxl { ThemeBlur => ThemeBlur::Xxxl }

    // Weights and fonts.
    ultra_light { Weight => Weight::UltraLight }
    thin { Weight => Weight::Thin }
    regular { Weight => Weight::Regular }
    medium { Weight => Weight::Medium }
    semibold { Weight => Weight::Semibold }
    bold { Weight => Weight::Bold }
    heavy { Weight => Weight::Heavy }
    black { Weight => Weight::Black, Color => Color::BLACK }
    large_title { Font => Font::large_title() }
    title { Font => Font::title() }
    title2 { Font => Font::title2() }
    title3 { Font => Font::title3() }
    headline { Font => Font::headline() }
    body { Font => Font::body() }
    callout { Font => Font::callout() }
    subheadline { Font => Font::subheadline() }
    footnote { Font => Font::footnote() }
    caption { Font => Font::caption(), WindowControlsStyle => WindowControlsStyle::Caption }
    caption2 { Font => Font::caption2() }

    // Animations and transitions.
    linear { Animation => Animation::linear(0.25) }
    ease_in { Animation => Animation::ease_in(0.25) }
    ease_out { Animation => Animation::ease_out(0.25) }
    ease_in_out { Animation => Animation::ease_in_out(0.35) }
    spring { Animation => Animation::spring(0.5, 0.825) }
    smooth { Animation => Animation::smooth(0.4), Spring => Spring::smooth() }
    snappy { Spring => Spring::snappy() }
    bouncy { Spring => Spring::bouncy() }
    opacity { Transition => Transition::opacity(), KeyframeProperty => KeyframeProperty::Opacity }
    identity { Transition => Transition::identity() }
    scale { Transition => Transition::scale(0.0, Alignment::CENTER), KeyframeProperty => KeyframeProperty::Scale }
    offset_x { KeyframeProperty => KeyframeProperty::OffsetX }
    offset_y { KeyframeProperty => KeyframeProperty::OffsetY }
    scale_x { KeyframeProperty => KeyframeProperty::ScaleX }
    scale_y { KeyframeProperty => KeyframeProperty::ScaleY }
    rotation { KeyframeProperty => KeyframeProperty::Rotation }
    skew_x { KeyframeProperty => KeyframeProperty::SkewX }
    skew_y { KeyframeProperty => KeyframeProperty::SkewY }
    blur { KeyframeProperty => KeyframeProperty::Blur }
    slide { Transition => Transition::slide(), PageTransition => PageTransition::Slide }

    // Blend modes.
    normal { BlendMode => BlendMode::Normal, GesturePriority => GesturePriority::Normal }
    multiply { BlendMode => BlendMode::Multiply }
    darken { BlendMode => BlendMode::Darken }
    color_burn { BlendMode => BlendMode::ColorBurn }
    plus_darker { BlendMode => BlendMode::PlusDarker }
    screen { BlendMode => BlendMode::Screen, FloatingBoundary => FloatingBoundary::Screen }
    lighten { BlendMode => BlendMode::Lighten }
    color_dodge { BlendMode => BlendMode::ColorDodge }
    plus_lighter { BlendMode => BlendMode::PlusLighter }
    overlay { BlendMode => BlendMode::Overlay }
    soft_light { BlendMode => BlendMode::SoftLight }
    hard_light { BlendMode => BlendMode::HardLight }
    difference { BlendMode => BlendMode::Difference }
    exclusion { BlendMode => BlendMode::Exclusion }
    hue { BlendMode => BlendMode::Hue }
    saturation { BlendMode => BlendMode::Saturation }
    color { BlendMode => BlendMode::Color }
    luminosity { BlendMode => BlendMode::Luminosity }

    // Glass colours.
    glass_ultra_thin { ThemeColor => ThemeColor::GlassUltraThin }
    glass_thin { ThemeColor => ThemeColor::GlassThin }
    glass_regular { ThemeColor => ThemeColor::GlassRegular }
    glass_thick { ThemeColor => ThemeColor::GlassThick }
    glass_ultra_thick { ThemeColor => ThemeColor::GlassUltraThick }

    // Paths and strokes.
    non_zero { FillRule => FillRule::NonZero }
    even_odd { FillRule => FillRule::EvenOdd }
    butt { LineCap => LineCap::Butt }
    miter { LineJoin => LineJoin::Miter }
    bevel { LineJoin => LineJoin::Bevel }
    round { LineCap => LineCap::Round, LineJoin => LineJoin::Round }
    square { LineCap => LineCap::Square }
    inside { StrokeAlignment => StrokeAlignment::Inside }
    outside { StrokeAlignment => StrokeAlignment::Outside }
    above_fill { StrokePaintOrder => StrokePaintOrder::AboveFill }
    below_fill { StrokePaintOrder => StrokePaintOrder::BelowFill }

    // Pointer shapes and accessibility roles; the names several of them have are in one place.
    automatic { PointerStyle => PointerStyle::Automatic, WindowControlsStyle => WindowControlsStyle::Automatic }
    traffic_lights { WindowControlsStyle => WindowControlsStyle::TrafficLights }
    system { TitleBar => TitleBar::System }
    hidden { TitleBar => TitleBar::Hidden }
    integrated { TitleBar => TitleBar::Integrated }
    arrow { PointerStyle => PointerStyle::Arrow }
    pointer { PointerStyle => PointerStyle::Pointer }
    text { PointerStyle => PointerStyle::Text }
    crosshair { PointerStyle => PointerStyle::Crosshair }
    r#move { PointerStyle => PointerStyle::Move }
    wait { PointerStyle => PointerStyle::Wait }
    progress { PointerStyle => PointerStyle::Progress, AccessRole => AccessRole::Progress }
    resize_horizontal { PointerStyle => PointerStyle::ResizeHorizontal }
    resize_vertical { PointerStyle => PointerStyle::ResizeVertical }
    resize_nwse { PointerStyle => PointerStyle::ResizeNwse }
    resize_nesw { PointerStyle => PointerStyle::ResizeNesw }
    not_allowed { PointerStyle => PointerStyle::NotAllowed }
    none { AccessRole => AccessRole::None, PageTransition => PageTransition::None }
    group { AccessRole => AccessRole::Group }
    label { AccessRole => AccessRole::Label }
    heading { AccessRole => AccessRole::Heading }
    button { AccessRole => AccessRole::Button }
    link { AccessRole => AccessRole::Link }
    toggle { AccessRole => AccessRole::Toggle }
    checkbox { AccessRole => AccessRole::Checkbox }
    slider { AccessRole => AccessRole::Slider }
    stepper { AccessRole => AccessRole::Stepper }
    text_field { AccessRole => AccessRole::TextField }
    text_area { AccessRole => AccessRole::TextArea }
    password_field { AccessRole => AccessRole::PasswordField }
    image { AccessRole => AccessRole::Image }
    video { AccessRole => AccessRole::Video }
    list { AccessRole => AccessRole::List }
    list_item { AccessRole => AccessRole::ListItem }
    list_box { AccessRole => AccessRole::ListBox }
    list_box_option { AccessRole => AccessRole::ListBoxOption }
    scroll_view { AccessRole => AccessRole::ScrollView }
    menu_item { AccessRole => AccessRole::MenuItem }
    popup_button { AccessRole => AccessRole::PopupButton }
    separator { AccessRole => AccessRole::Separator }
    menu { AccessRole => AccessRole::Menu, Key => Key::Menu }
    tab { AccessRole => AccessRole::Tab, Key => Key::Tab }

    // Keys, for `on_key_press(.enter, ..)`.
    a { Key => Key::Letter('A') }
    b { Key => Key::Letter('B') }
    c { Key => Key::Letter('C') }
    d { Key => Key::Letter('D') }
    e { Key => Key::Letter('E') }
    f { Key => Key::Letter('F') }
    g { Key => Key::Letter('G') }
    h { Key => Key::Letter('H') }
    i { Key => Key::Letter('I') }
    j { Key => Key::Letter('J') }
    k { Key => Key::Letter('K') }
    l { Key => Key::Letter('L') }
    m { Key => Key::Letter('M') }
    n { Key => Key::Letter('N') }
    o { Key => Key::Letter('O') }
    p { Key => Key::Letter('P') }
    q { Key => Key::Letter('Q') }
    r { Key => Key::Letter('R') }
    s { Key => Key::Letter('S') }
    t { Key => Key::Letter('T') }
    u { Key => Key::Letter('U') }
    v { Key => Key::Letter('V') }
    w { Key => Key::Letter('W') }
    x { Key => Key::Letter('X') }
    y { Key => Key::Letter('Y') }
    z { Key => Key::Letter('Z') }
    digit0 { Key => Key::Digit(0) }
    digit1 { Key => Key::Digit(1) }
    digit2 { Key => Key::Digit(2) }
    digit3 { Key => Key::Digit(3) }
    digit4 { Key => Key::Digit(4) }
    digit5 { Key => Key::Digit(5) }
    digit6 { Key => Key::Digit(6) }
    digit7 { Key => Key::Digit(7) }
    digit8 { Key => Key::Digit(8) }
    digit9 { Key => Key::Digit(9) }
    backquote { Key => Key::Symbol('`') }
    minus { Key => Key::Symbol('-') }
    equal { Key => Key::Symbol('=') }
    left_bracket { Key => Key::Symbol('[') }
    right_bracket { Key => Key::Symbol(']') }
    backslash { Key => Key::Symbol('\\') }
    semicolon { Key => Key::Symbol(';') }
    quote { Key => Key::Symbol('\'') }
    comma { Key => Key::Symbol(',') }
    period { Key => Key::Symbol('.') }
    slash { Key => Key::Symbol('/') }
    f1 { Key => Key::Function(1) }
    f2 { Key => Key::Function(2) }
    f3 { Key => Key::Function(3) }
    f4 { Key => Key::Function(4) }
    f5 { Key => Key::Function(5) }
    f6 { Key => Key::Function(6) }
    f7 { Key => Key::Function(7) }
    f8 { Key => Key::Function(8) }
    f9 { Key => Key::Function(9) }
    f10 { Key => Key::Function(10) }
    f11 { Key => Key::Function(11) }
    f12 { Key => Key::Function(12) }
    enter { Key => Key::Enter }
    escape { Key => Key::Escape }
    backspace { Key => Key::Backspace }
    space { Key => Key::Space }
    delete { Key => Key::Delete }
    insert { Key => Key::Insert }
    home { Key => Key::Home }
    page_up { Key => Key::PageUp }
    page_down { Key => Key::PageDown }
    left { Key => Key::Left }
    right { Key => Key::Right }
    up { Key => Key::Up }
    down { Key => Key::Down }

    // Existing blanket and reactive conversions, without new From implementations.
    namespaces {
        Prop<Color> => [Color, ThemeColor],
        Prop<ShapeStyle> => [Color, ThemeColor],
        Prop<Font> => [Font],
        Prop<Weight> => [Weight],
        Prop<ColorScheme> => [ColorScheme],
        Prop<TextAlignment> => [TextAlignment],
        Prop<TruncationMode> => [TruncationMode],
    }
}

/// `.infinity` is a length too, where a number is taken: `.frame(max_width: .infinity)`.
impl elg_ui::Number for infinity {
    fn to_f32(self) -> f32 {
        f32::INFINITY
    }
}

/// A blur radius of the theme as a number: `.backdrop_blur(.xl)`, where the radius is a length.
macro_rules! blur_radii {
    ($($name:ident),*) => {$(
        impl IntoProp<f32> for $name {
            fn into_prop(self) -> Prop<f32> {
                ThemeBlur::from(self).into_prop()
            }
        }
    )*};
}

blur_radii!(xs, sm, md, lg, xl, xxl, xxxl);

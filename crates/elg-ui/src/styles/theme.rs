//! Colours by what they are for, in a light and a dark scheme, and the environment values that
//! choose among them.

use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::styles::tokens::Tokens;
use crate::view::{IntoView, View};
use elg_paint::{Color, ShapeStyle};

/// Whether colours come from the light or the dark set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

/// A colour by its role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeColor {
    Background,
    Surface,
    SurfaceRaised,
    Outline,
    Primary,
    Secondary,
    Tertiary,
    Accent,
    OnAccent,
    Danger,
    Success,
    Warning,
    GlassUltraThin,
    GlassThin,
    GlassRegular,
    GlassThick,
    GlassUltraThick,
}

/// A blur radius by its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeBlur {
    Xs,
    Sm,
    Md,
    Lg,
    Xl,
    Xxl,
    Xxxl,
}

/// The colours of one scheme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColors {
    pub background: Color,
    pub surface: Color,
    pub surface_raised: Color,
    pub outline: Color,
    pub primary: Color,
    pub secondary: Color,
    pub tertiary: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub danger: Color,
    pub success: Color,
    pub warning: Color,
    pub glass_ultra_thin: Color,
    pub glass_thin: Color,
    pub glass_regular: Color,
    pub glass_thick: Color,
    pub glass_ultra_thick: Color,
}

impl ThemeColors {
    /// The colour for `token`.
    pub fn get(&self, token: ThemeColor) -> Color {
        match token {
            ThemeColor::Background => self.background,
            ThemeColor::Surface => self.surface,
            ThemeColor::SurfaceRaised => self.surface_raised,
            ThemeColor::Outline => self.outline,
            ThemeColor::Primary => self.primary,
            ThemeColor::Secondary => self.secondary,
            ThemeColor::Tertiary => self.tertiary,
            ThemeColor::Accent => self.accent,
            ThemeColor::OnAccent => self.on_accent,
            ThemeColor::Danger => self.danger,
            ThemeColor::Success => self.success,
            ThemeColor::Warning => self.warning,
            ThemeColor::GlassUltraThin => self.glass_ultra_thin,
            ThemeColor::GlassThin => self.glass_thin,
            ThemeColor::GlassRegular => self.glass_regular,
            ThemeColor::GlassThick => self.glass_thick,
            ThemeColor::GlassUltraThick => self.glass_ultra_thick,
        }
    }
}

/// Blur radii in points, the same in both schemes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlurTokens {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
    pub xxxl: f32,
}

impl BlurTokens {
    pub fn get(&self, token: ThemeBlur) -> f32 {
        match token {
            ThemeBlur::Xs => self.xs,
            ThemeBlur::Sm => self.sm,
            ThemeBlur::Md => self.md,
            ThemeBlur::Lg => self.lg,
            ThemeBlur::Xl => self.xl,
            ThemeBlur::Xxl => self.xxl,
            ThemeBlur::Xxxl => self.xxxl,
        }
    }
}

/// The colours and blurs the built-in views use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub light: ThemeColors,
    pub dark: ThemeColors,
    pub blur: BlurTokens,
}

impl Theme {
    /// The theme that `tokens` make: the roles `accent`, `on_accent`, `primary` and `secondary` are
    /// the values of the tokens `color.accent`, `color.on_accent`, `color.text` and
    /// `color.text_secondary`, and each other role and each blur is that of the token of the classic
    /// file for it.
    pub fn from_tokens(tokens: &Tokens) -> Self {
        let colors = |scheme: ColorScheme| {
            let classic = |name: &str| tokens.colour(&format!("classic.color.{name}"), scheme);

            ThemeColors {
                background: classic("background"),
                surface: classic("surface"),
                surface_raised: classic("surface_raised"),
                outline: classic("outline"),
                primary: tokens.colour("color.text", scheme),
                secondary: tokens.colour("color.text_secondary", scheme),
                tertiary: classic("tertiary"),
                accent: tokens.colour("color.accent", scheme),
                on_accent: tokens.colour("color.on_accent", scheme),
                danger: classic("danger"),
                success: classic("success"),
                warning: classic("warning"),
                glass_ultra_thin: classic("glass_ultra_thin"),
                glass_thin: classic("glass_thin"),
                glass_regular: classic("glass_regular"),
                glass_thick: classic("glass_thick"),
                glass_ultra_thick: classic("glass_ultra_thick"),
            }
        };
        let blur = |name: &str| tokens.length(&format!("classic.blur.{name}"), ColorScheme::Light);

        Self {
            light: colors(ColorScheme::Light),
            dark: colors(ColorScheme::Dark),
            blur: BlurTokens {
                xs: blur("xs"),
                sm: blur("sm"),
                md: blur("md"),
                lg: blur("lg"),
                xl: blur("xl"),
                xxl: blur("xxl"),
                xxxl: blur("xxxl"),
            },
        }
    }

    /// The colours of `scheme`.
    pub fn colors(&self, scheme: ColorScheme) -> &ThemeColors {
        match scheme {
            ColorScheme::Dark => &self.dark,
            ColorScheme::Light => &self.light,
        }
    }

    /// The classic theme: the colours and blurs that views had before they read tokens.
    pub fn classic() -> Self {
        let glass = |r: f32, g: f32, b: f32, alphas: [f32; 5]| {
            alphas.map(|alpha| Color::new(r, g, b, alpha))
        };
        let [lu, lt, lr, lk, lx] = glass(0.97, 0.97, 0.98, [0.2, 0.38, 0.55, 0.72, 0.86]);
        let [du, dt, dr, dk, dx] = glass(0.11, 0.11, 0.12, [0.3, 0.45, 0.6, 0.74, 0.86]);

        Self {
            light: ThemeColors {
                background: Color::hex(0xF5F5F7),
                surface: Color::hex(0xFFFFFF),
                surface_raised: Color::hex(0xECECEF),
                outline: Color::hex(0xD1D1D6),
                primary: Color::hex(0x1C1C1E),
                secondary: Color::hex(0x6C6C70),
                tertiary: Color::hex(0xAEAEB2),
                accent: Color::hex(0x0A84FF),
                on_accent: Color::WHITE,
                danger: Color::hex(0xFF3B30),
                success: Color::hex(0x34C759),
                warning: Color::hex(0xFF9F0A),
                glass_ultra_thin: lu,
                glass_thin: lt,
                glass_regular: lr,
                glass_thick: lk,
                glass_ultra_thick: lx,
            },
            dark: ThemeColors {
                background: Color::hex(0x1C1C1E),
                surface: Color::hex(0x2C2C2E),
                surface_raised: Color::hex(0x3A3A3C),
                outline: Color::hex(0x48484A),
                primary: Color::hex(0xF2F2F7),
                secondary: Color::hex(0xAEAEB2),
                tertiary: Color::hex(0x636366),
                accent: Color::hex(0x0A84FF),
                on_accent: Color::WHITE,
                danger: Color::hex(0xFF453A),
                success: Color::hex(0x30D158),
                warning: Color::hex(0xFFD60A),
                glass_ultra_thin: du,
                glass_thin: dt,
                glass_regular: dr,
                glass_thick: dk,
                glass_ultra_thick: dx,
            },
            blur: BlurTokens {
                xs: 4.0,
                sm: 8.0,
                md: 12.0,
                lg: 16.0,
                xl: 24.0,
                xxl: 40.0,
                xxxl: 64.0,
            },
        }
    }
}

/// Whether the light or the dark colours are in use. Light unless set.
pub struct ColorSchemeKey;

impl EnvironmentKey for ColorSchemeKey {
    type Value = ColorScheme;
    const NAME: &'static str = "elg.color_scheme";

    fn default_value(_: &EnvironmentValues) -> ColorScheme {
        ColorScheme::Light
    }
}

/// The colours and blurs in use. Unless set, the theme that the tokens of the environment make.
pub struct ThemeKey;

impl EnvironmentKey for ThemeKey {
    type Value = Theme;
    const NAME: &'static str = "elg.theme";

    fn default_value(environment: &EnvironmentValues) -> Theme {
        environment.tokens().theme()
    }
}

/// The colour text and shapes with no colour of their own take: the primary one.
pub struct ForegroundKey;

impl EnvironmentKey for ForegroundKey {
    type Value = Color;
    const NAME: &'static str = "elg.foreground";

    fn default_value(environment: &EnvironmentValues) -> Color {
        environment.color(ThemeColor::Primary)
    }
}

/// Optional paint style (such as a gradient) for text and shapes that inherit foreground style.
/// When `None`, views fall back to [`ForegroundKey`].
pub struct ForegroundStyleKey;

impl EnvironmentKey for ForegroundStyleKey {
    type Value = Option<ShapeStyle>;
    const NAME: &'static str = "elg.foreground_style";

    fn default_value(_: &EnvironmentValues) -> Option<ShapeStyle> {
        None
    }
}

/// The colour of what is active: the accent one.
pub struct TintKey;

impl EnvironmentKey for TintKey {
    type Value = Color;
    const NAME: &'static str = "elg.tint";

    fn default_value(environment: &EnvironmentValues) -> Color {
        environment.color(ThemeColor::Accent)
    }
}

impl EnvironmentValues {
    /// The colour for `token` in the theme and scheme here. A tracked read.
    pub fn color(&self, token: ThemeColor) -> Color {
        self.get::<ThemeKey>()
            .colors(self.get::<ColorSchemeKey>())
            .get(token)
    }

    /// The blur for `token` in the theme here. A tracked read.
    pub fn blur(&self, token: ThemeBlur) -> f32 {
        self.get::<ThemeKey>().blur.get(token)
    }

    /// The active foreground fill style: [`ForegroundStyleKey`] if set, otherwise
    /// [`ForegroundKey`] as a solid colour. A tracked read.
    pub fn foreground_style(&self) -> ShapeStyle {
        self.get::<ForegroundStyleKey>()
            .unwrap_or_else(|| ShapeStyle::Color(self.get::<ForegroundKey>()))
    }
}

impl IntoProp<Color> for ThemeColor {
    fn into_prop(self) -> Prop<Color> {
        Prop::from_environment(move |environment| environment.color(self))
    }
}

impl IntoProp<ShapeStyle> for ThemeColor {
    fn into_prop(self) -> Prop<ShapeStyle> {
        Prop::from_environment(move |environment| ShapeStyle::Color(environment.color(self)))
    }
}

impl IntoProp<f32> for ThemeBlur {
    fn into_prop(self) -> Prop<f32> {
        Prop::from_environment(move |environment| environment.blur(self))
    }
}

/// The modifier that sets the colour of what is active.
#[crate::dot_helpers]
pub trait TintExt: IntoView + Sized {
    /// The accent colour of the controls inside, which is the accent of the theme unless set.
    fn tint(self, color: impl IntoProp<Color>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<TintKey>(color)
    }
}

impl<V: IntoView> TintExt for V {}

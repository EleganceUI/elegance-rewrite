//! Fonts as views ask for them: a family, a size, a weight and a slant, and the registered fonts
//! that they are drawn with.

use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::styles::theme::{ForegroundKey, ForegroundStyleKey};
use crate::view::{IntoView, View};
use elg_paint::{Color, ShapeStyle};
use elg_text::{FontFeature, FontId, FontLibrary};
use std::sync::Arc;

/// How heavy a font is: the named weights, and any between them, from 1 to 1000. A font that has
/// no face of the weight is drawn with the nearest it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Weight(u16);

#[allow(non_upper_case_globals)]
impl Weight {
    pub const UltraLight: Self = Self(100);
    pub const Thin: Self = Self(200);
    pub const Light: Self = Self(300);
    pub const Regular: Self = Self(400);
    pub const Medium: Self = Self(500);
    pub const Semibold: Self = Self(600);
    pub const Bold: Self = Self(700);
    pub const Heavy: Self = Self(800);
    pub const Black: Self = Self(900);

    /// The weight `value`, which is held to 1 to 1000.
    pub const fn new(value: u16) -> Self {
        Self(if value < 1 {
            1
        } else if value > 1000 {
            1000
        } else {
            value
        })
    }

    pub const fn value(self) -> u16 {
        self.0
    }
}

impl Default for Weight {
    fn default() -> Self {
        Self::Regular
    }
}

impl From<u16> for Weight {
    fn from(value: u16) -> Self {
        Self::new(value)
    }
}

/// A font: a family, where an empty one is the platform font, a size in points, a weight,
/// whether it is slanted, and OpenType features.
#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    family: String,
    size: f32,
    weight: Weight,
    italic: bool,
    features: Vec<FontFeature>,
}

impl Default for Font {
    fn default() -> Self {
        Self::body()
    }
}

#[crate::dot_helpers]
impl Font {
    /// The font of the platform: Inter on the web, and on a desktop the font of the system. It is
    /// what text is drawn with unless it is given another, and what [`Font::default`] is.
    pub fn platform(size: f32, weight: impl Into<Weight>) -> Self {
        Self::custom("", size, weight)
    }

    /// Inter, which is in every app.
    pub fn inter(size: f32, weight: impl Into<Weight>) -> Self {
        Self::custom(super::bundled::INTER, size, weight)
    }

    /// JetBrains Mono, which is in every app.
    pub fn mono(size: f32, weight: impl Into<Weight>) -> Self {
        Self::custom(super::bundled::MONO, size, weight)
    }

    /// A font of a family that was registered.
    pub fn custom(family: impl Into<String>, size: f32, weight: impl Into<Weight>) -> Self {
        Self {
            family: family.into(),
            size,
            weight: weight.into(),
            italic: false,
            features: Vec::new(),
        }
    }

    pub fn weight(mut self, weight: impl Into<Weight>) -> Self {
        self.weight = weight.into();

        self
    }

    pub fn bold(self) -> Self {
        self.weight(Weight::Bold)
    }

    pub fn with_size(mut self, size: impl Number) -> Self {
        let size = size.to_f32();
        self.size = size;

        self
    }

    pub fn italic(mut self, italic: bool) -> Self {
        self.italic = italic;

        self
    }

    /// Uses tabular (equal-width) figures (`tnum = 1`) so changing numbers stay aligned.
    pub fn monospaced_digits(self) -> Self {
        self.feature(FontFeature::TABULAR_FIGURES)
    }

    /// Sets an OpenType feature on this font, replacing any earlier entry with the same tag.
    pub fn feature(mut self, feature: FontFeature) -> Self {
        if let Some(existing) = self.features.iter_mut().find(|f| f.tag == feature.tag) {
            existing.value = feature.value;
        } else {
            self.features.push(feature);
        }

        self
    }

    /// Sets multiple OpenType features on this font.
    pub fn features(mut self, features: impl IntoIterator<Item = FontFeature>) -> Self {
        for feature in features {
            self = self.feature(feature);
        }

        self
    }

    pub fn family(&self) -> &str {
        &self.family
    }

    pub fn size(&self) -> f32 {
        self.size
    }

    pub fn font_weight(&self) -> Weight {
        self.weight
    }

    pub fn is_italic(&self) -> bool {
        self.italic
    }

    pub fn font_features(&self) -> &[FontFeature] {
        &self.features
    }

    pub fn large_title() -> Self {
        Self::platform(30.0, Weight::Bold)
    }

    pub fn title() -> Self {
        Self::platform(24.0, Weight::Semibold)
    }

    pub fn title2() -> Self {
        Self::platform(20.0, Weight::Semibold)
    }

    pub fn title3() -> Self {
        Self::platform(17.0, Weight::Semibold)
    }

    pub fn headline() -> Self {
        Self::platform(15.0, Weight::Semibold)
    }

    pub fn body() -> Self {
        Self::platform(15.0, Weight::Regular)
    }

    pub fn callout() -> Self {
        Self::platform(14.0, Weight::Regular)
    }

    pub fn subheadline() -> Self {
        Self::platform(13.0, Weight::Regular)
    }

    pub fn footnote() -> Self {
        Self::platform(12.0, Weight::Regular)
    }

    pub fn caption() -> Self {
        Self::platform(12.0, Weight::Regular)
    }

    pub fn caption2() -> Self {
        Self::platform(11.0, Weight::Regular)
    }
}

/// The font of the text below, which a text takes unless it is given another. Its size and weight
/// are those of the tokens `classic.font.default.size` and `classic.font.default.weight`.
pub struct FontKey;

impl EnvironmentKey for FontKey {
    type Value = Font;

    const NAME: &'static str = "elg.font";

    fn default_value(environment: &EnvironmentValues) -> Font {
        Font::platform(
            environment.token_font_size("classic.font.default.size"),
            Weight::new(environment.token_font_weight("classic.font.default.weight")),
        )
    }
}

/// The fonts that are registered and the family that the platform font is drawn with.
#[derive(Clone)]
pub struct Fonts {
    library: Arc<FontLibrary>,
    platform_family: String,
}

impl Fonts {
    /// `library` has the fonts, and the faces of `platform_family` are the platform font.
    pub fn new(library: Arc<FontLibrary>, platform_family: impl Into<String>) -> Self {
        Self {
            library,
            platform_family: platform_family.into(),
        }
    }

    /// The fonts of an app: those of `library` (the platform font among them, as the faces of
    /// `platform_family`, if it has one), the fonts of the icon sets, and the bundled Inter and
    /// JetBrains Mono, which text falls back to for the glyphs and the fonts that are not there. With
    /// no `platform_family`, or one that `library` has no face of, the platform font is Inter.
    pub fn bundled(library: FontLibrary, platform_family: Option<&str>) -> Self {
        Self::bundled_at(
            library,
            platform_family,
            super::bundled::default_extended_base(),
        )
    }

    /// [`bundled`](Self::bundled), with the address of the extended Inter and JetBrains Mono (the
    /// files of `assets/fonts/extended/`, which have Greek, Cyrillic and the rest of what the bundled
    /// Latin fonts lack) given: `extended_base` is where the first text with a character of theirs
    /// fetches them from, as `https://example.com/fonts/`. None: there are none to fetch, which is
    /// so on a desktop, where the system has fonts for those characters.
    pub fn bundled_at(
        mut library: FontLibrary,
        platform_family: Option<&str>,
        extended_base: Option<&str>,
    ) -> Self {
        let extended = super::bundled::register_bundled(&mut library, extended_base);
        let downloads = super::sources::register_sources(&mut library);
        let family = platform_family
            .filter(|family| {
                library
                    .find(family, elg_text::Weight::REGULAR, false)
                    .is_some()
            })
            .unwrap_or(super::bundled::INTER);

        Self::assemble(library, family.to_owned(), Some((downloads, extended)))
    }

    /// The same, with the fonts of the icon sets that are registered now added to `library`: icons
    /// are drawn with them.
    pub fn with_icons(library: FontLibrary, platform_family: impl Into<String>) -> Self {
        Self::assemble(library, platform_family.into(), None)
    }

    /// Adds the icon fonts to `library`, shares it, and starts the fetches that are waiting.
    fn assemble(
        mut library: FontLibrary,
        platform_family: String,
        fonts: Option<(
            super::sources::FontDownloads,
            Option<super::bundled::ExtendedFonts>,
        )>,
    ) -> Self {
        let icons = crate::graphics::icons::register_icon_fonts(&mut library);
        let library = Arc::new(library);

        icons.attach(&library);

        if let Some((fonts, extended)) = fonts {
            fonts.attach(&library);

            if let Some(extended) = extended {
                extended.attach(&library);
            }
        }

        Self::new(library, platform_family)
    }

    pub fn library(&self) -> &Arc<FontLibrary> {
        &self.library
    }

    /// The registered face that draws `font`: of its family, with the nearest weight. An empty family
    /// is the platform font's. A family that has no face (a font that has not come yet) is Inter's,
    /// which every app has, and the platform font's where it has none.
    pub fn resolve(&self, font: &Font) -> Option<FontId> {
        let weight = elg_text::Weight(font.weight.value());
        let family = if font.family.is_empty() {
            &self.platform_family
        } else {
            &font.family
        };

        self.library
            .find(family, weight, font.italic)
            .or_else(|| {
                self.library
                    .find(super::bundled::INTER, weight, font.italic)
            })
            .or_else(|| {
                self.library
                    .find(&self.platform_family, weight, font.italic)
            })
    }
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fonts")
            .field("fonts", &self.library.len())
            .field("platform_family", &self.platform_family)
            .finish()
    }
}

/// The registered fonts of the window the views below are in. None: nothing has a face to be drawn
/// with, and text takes no room.
pub struct FontsKey;

impl EnvironmentKey for FontsKey {
    type Value = Option<Fonts>;

    const NAME: &'static str = "elg.fonts";

    fn default_value(_: &EnvironmentValues) -> Option<Fonts> {
        None
    }
}

/// The modifiers that set the font and the foreground for what is inside.
#[crate::dot_helpers]
pub trait FontExt: IntoView + Sized {
    /// The font of the text inside, unless it is given another.
    fn font(self, font: impl IntoProp<Font>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<FontKey>(font)
    }

    /// The weight of the font inside, which keeps its size and family.
    fn font_weight(self, weight: impl IntoProp<Weight>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        let weight: Prop<Weight> = weight.into_prop();

        self.environment::<FontKey>(Prop::from_environment(move |environment| {
            environment.get::<FontKey>().weight(weight.get(environment))
        }))
    }

    /// The fill style (colour, gradient, or backdrop) of the text and shapes inside that have
    /// none of their own.
    fn foreground_style(self, style: impl IntoProp<ShapeStyle>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        let style: Prop<ShapeStyle> = style.into_prop();

        if let Some(ShapeStyle::Color(color)) = style.static_value() {
            return self
                .environment::<ForegroundStyleKey>(None)
                .environment::<ForegroundKey>(*color);
        }

        let for_color = style.clone();
        let fallback =
            Prop::from_environment(move |environment| match for_color.get(environment) {
                ShapeStyle::Color(c) => c,
                ShapeStyle::Linear(g) => g.stops.0.first().map_or(Color::WHITE, |s| s.color),
                ShapeStyle::Radial(g) => g.stops.0.first().map_or(Color::WHITE, |s| s.color),
                ShapeStyle::Elliptical(g) => g.stops.0.first().map_or(Color::WHITE, |s| s.color),
                ShapeStyle::Angular(g) => g.stops.0.first().map_or(Color::WHITE, |s| s.color),
                ShapeStyle::Backdrop(b) => b.tint,
            });
        let for_style = Prop::from_environment(move |environment| Some(style.get(environment)));

        self.environment::<ForegroundKey>(fallback)
            .environment::<ForegroundStyleKey>(for_style)
    }

    /// Sets whether the font inside is slanted (italic), keeping its family, size, and weight.
    fn italic(self, italic: impl IntoProp<bool>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;
        use crate::text::typography::ItalicKey;

        let italic: Prop<bool> = italic.into_prop();

        self.environment::<ItalicKey>(Prop::from_environment(move |environment| {
            Some(italic.get(environment))
        }))
    }

    /// Uses tabular (equal-width) figures (`tnum = 1`) for text inside.
    fn monospaced_digits(self) -> View {
        self.font_feature(FontFeature::TABULAR_FIGURES)
    }

    /// Enables or configures an OpenType feature on text inside.
    fn font_feature(self, feature: impl IntoProp<FontFeature>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;
        use crate::text::typography::FontFeaturesKey;

        let feature: Prop<FontFeature> = feature.into_prop();

        self.environment::<FontFeaturesKey>(Prop::from_environment(move |environment| {
            let mut features = environment.get::<FontFeaturesKey>();
            let next = feature.get(environment);
            if let Some(existing) = features.iter_mut().find(|f| f.tag == next.tag) {
                existing.value = next.value;
            } else {
                features.push(next);
            }
            features
        }))
    }

    /// Configures multiple OpenType features on text inside.
    fn font_features(self, features: impl IntoProp<Vec<FontFeature>>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;
        use crate::text::typography::FontFeaturesKey;

        let features: Prop<Vec<FontFeature>> = features.into_prop();

        self.environment::<FontFeaturesKey>(Prop::from_environment(move |environment| {
            let mut combined = environment.get::<FontFeaturesKey>();
            for next in features.get(environment) {
                if let Some(existing) = combined.iter_mut().find(|f| f.tag == next.tag) {
                    existing.value = next.value;
                } else {
                    combined.push(next);
                }
            }
            combined
        }))
    }
}

impl<V: IntoView> FontExt for V {}

//! Typography environment keys, view modifiers, and shared layout caching for `Text` and
//! `StyledText`.

use crate::environment::prop::{IntoProp, Number, Prop};
use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::text::font::Font;
use crate::view::{IntoView, View};
use elg_paint::{Color, TextShadow, TextStroke};
use elg_text::{FontFeature, FontId, LayoutOptions, TextAlignment, TextLayout, TruncationMode};
use std::cell::RefCell;
use std::rc::Rc;

/// How the line box height of text is determined when overridden from the font's natural metrics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineHeight {
    /// Explicit line box height in points, with symmetric half-leading.
    Exact(f32),
    /// Multiplier applied to the font's natural line height, with symmetric half-leading.
    Multiple(f32),
}

/// Extra vertical space between consecutive lines of text, in points.
pub struct LineSpacingKey;

impl EnvironmentKey for LineSpacingKey {
    type Value = f32;

    const NAME: &'static str = "elg.line_spacing";

    fn default_value(_: &EnvironmentValues) -> f32 {
        0.0
    }
}

/// Explicit line height override for text below.
pub struct LineHeightKey;

impl EnvironmentKey for LineHeightKey {
    type Value = Option<LineHeight>;

    const NAME: &'static str = "elg.line_height";

    fn default_value(_: &EnvironmentValues) -> Option<LineHeight> {
        None
    }
}

/// Extra horizontal space between character clusters, in points.
pub struct TrackingKey;

impl EnvironmentKey for TrackingKey {
    type Value = f32;

    const NAME: &'static str = "elg.tracking";

    fn default_value(_: &EnvironmentValues) -> f32 {
        0.0
    }
}

/// Where text is truncated when it exceeds its line limit or maximum height.
pub struct TruncationModeKey;

impl EnvironmentKey for TruncationModeKey {
    type Value = TruncationMode;

    const NAME: &'static str = "elg.truncation_mode";

    fn default_value(_: &EnvironmentValues) -> TruncationMode {
        TruncationMode::Tail
    }
}

/// Maximum number of lines shown by text views below (`0` means no limit).
pub struct LineLimitKey;

impl EnvironmentKey for LineLimitKey {
    type Value = usize;

    const NAME: &'static str = "elg.line_limit";

    fn default_value(_: &EnvironmentValues) -> usize {
        0
    }
}

/// Horizontal alignment of lines within multi-line text views below.
pub struct TextAlignmentKey;

impl EnvironmentKey for TextAlignmentKey {
    type Value = TextAlignment;

    const NAME: &'static str = "elg.text_alignment";

    fn default_value(_: &EnvironmentValues) -> TextAlignment {
        TextAlignment::Leading
    }
}

/// Whether text views below use an italic face (`None` leaves the font's own slant intact).
pub struct ItalicKey;

impl EnvironmentKey for ItalicKey {
    type Value = Option<bool>;

    const NAME: &'static str = "elg.italic";

    fn default_value(_: &EnvironmentValues) -> Option<bool> {
        None
    }
}

/// OpenType font features inherited by text views below, applied on top of `FontKey`'s features.
pub struct FontFeaturesKey;

impl EnvironmentKey for FontFeaturesKey {
    type Value = Vec<FontFeature>;

    const NAME: &'static str = "elg.font_features";

    fn default_value(_: &EnvironmentValues) -> Vec<FontFeature> {
        Vec::new()
    }
}

/// Whether text views below draw an underline.
pub struct UnderlineKey;

impl EnvironmentKey for UnderlineKey {
    type Value = bool;

    const NAME: &'static str = "elg.underline";

    fn default_value(_: &EnvironmentValues) -> bool {
        false
    }
}

/// Whether text views below draw a strikethrough line.
pub struct StrikethroughKey;

impl EnvironmentKey for StrikethroughKey {
    type Value = bool;

    const NAME: &'static str = "elg.strikethrough";

    fn default_value(_: &EnvironmentValues) -> bool {
        false
    }
}

/// Optional shadow drawn behind text views below.
pub struct TextShadowKey;

impl EnvironmentKey for TextShadowKey {
    type Value = Option<TextShadow>;

    const NAME: &'static str = "elg.text_shadow";

    fn default_value(_: &EnvironmentValues) -> Option<TextShadow> {
        None
    }
}

/// Optional outline drawn around text views below.
pub struct TextStrokeKey;

impl EnvironmentKey for TextStrokeKey {
    type Value = Option<TextStroke>;

    const NAME: &'static str = "elg.text_stroke";

    fn default_value(_: &EnvironmentValues) -> Option<TextStroke> {
        None
    }
}

/// A text shadow made by naming what differs from the default.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextShadowOptions {
    pub shadow: TextShadow,
}

#[crate::dot_helpers]
impl TextShadowOptions {
    pub fn color(mut self, color: impl Into<Color>) -> Self {
        self.shadow.color = color.into();

        self
    }

    /// The blur radius, in points.
    pub fn radius(mut self, radius: impl Number) -> Self {
        self.shadow.radius = radius.to_f32();

        self
    }

    pub fn x(mut self, x: impl Number) -> Self {
        self.shadow.x = x.to_f32();

        self
    }

    pub fn y(mut self, y: impl Number) -> Self {
        self.shadow.y = y.to_f32();

        self
    }
}

pub(crate) fn text_stroke_prop(
    color: impl IntoProp<Color>,
    width: impl IntoProp<f32>,
) -> Prop<TextStroke> {
    let color = color.into_prop();
    let width = width.into_prop();

    match (color.static_value(), width.static_value()) {
        (Some(&color), Some(&width)) => Prop::Value(TextStroke::new(color, width)),
        _ => Prop::from_environment(move |environment| {
            TextStroke::new(color.get(environment), width.get(environment))
        }),
    }
}

/// Typography modifiers that apply to `Text` and `StyledText` views inside any subtree via the
/// environment.
#[crate::dot_helpers]
pub trait TextExt: IntoView + Sized {
    /// Extra vertical space between consecutive lines, in points.
    fn line_spacing(self, spacing: impl IntoProp<f32>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<LineSpacingKey>(spacing)
    }

    /// Explicit line box height in points, vertically centered with symmetric half-leading.
    fn line_height(self, height: impl IntoProp<f32>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        let height = height.into_prop();

        self.environment::<LineHeightKey>(Prop::from_environment(move |environment| {
            Some(LineHeight::Exact(height.get(environment)))
        }))
    }

    /// Multiplier applied to the font's natural line height, with symmetric half-leading.
    fn line_height_multiple(self, multiple: impl IntoProp<f32>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        let multiple = multiple.into_prop();

        self.environment::<LineHeightKey>(Prop::from_environment(move |environment| {
            Some(LineHeight::Multiple(multiple.get(environment)))
        }))
    }

    /// Extra horizontal space between character clusters, in points. Positive widens, negative
    /// tightens.
    fn tracking(self, tracking: impl IntoProp<f32>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<TrackingKey>(tracking)
    }

    /// Where an ellipsis is placed when text exceeds its line limit or maximum height.
    fn truncation_mode(self, mode: impl IntoProp<TruncationMode>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<TruncationModeKey>(mode)
    }

    /// Maximum number of lines to show (`0` means no limit).
    fn line_limit(self, lines: impl IntoProp<usize>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<LineLimitKey>(lines)
    }

    /// Horizontal alignment of lines within multi-line text.
    fn multiline_text_alignment(self, alignment: impl IntoProp<TextAlignment>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<TextAlignmentKey>(alignment)
    }

    /// Draws an underline beneath text while `underline` is true.
    fn underline(self, underline: impl IntoProp<bool>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<UnderlineKey>(underline)
    }

    /// Draws a strikethrough line across text while `strikethrough` is true.
    fn strikethrough(self, strikethrough: impl IntoProp<bool>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<StrikethroughKey>(strikethrough)
    }

    /// Draws a shadow behind text glyphs.
    fn text_shadow(self, shadow: impl IntoProp<TextShadow>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        let shadow = shadow.into_prop();

        self.environment::<TextShadowKey>(match shadow.static_value() {
            Some(&value) => Prop::Value(Some(value)),
            None => Prop::from_environment(move |environment| Some(shadow.get(environment))),
        })
    }

    /// Draws a shadow behind text glyphs configured from [`TextShadowOptions`].
    fn text_shadow_with(
        self,
        options: impl FnOnce(TextShadowOptions) -> TextShadowOptions,
    ) -> View {
        self.text_shadow(options(TextShadowOptions::default()).shadow)
    }

    /// Draws an outline of `color` and `width` points around text glyphs.
    fn text_stroke(self, color: impl IntoProp<Color>, width: impl IntoProp<f32>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        let stroke = text_stroke_prop(color, width);

        self.environment::<TextStrokeKey>(match stroke.static_value() {
            Some(&value) => Prop::Value(Some(value)),
            None => Prop::from_environment(move |environment| Some(stroke.get(environment))),
        })
    }

    /// Alias for [`text_stroke`](Self::text_stroke).
    fn text_outline(self, color: impl IntoProp<Color>, width: impl IntoProp<f32>) -> View {
        self.text_stroke(color, width)
    }
}

impl<V: IntoView> TextExt for V {}

/// Resolved typography settings shared by `Text` and `StyledText`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextStyle {
    pub line_limit: usize,
    pub alignment: TextAlignment,
    pub line_spacing: f32,
    pub line_height: Option<LineHeight>,
    pub tracking: f32,
    pub truncation_mode: TruncationMode,
    pub underline: bool,
    pub strikethrough: bool,
    pub shadow: Option<TextShadow>,
    pub stroke: Option<TextStroke>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            line_limit: 0,
            alignment: TextAlignment::Leading,
            line_spacing: 0.0,
            line_height: None,
            tracking: 0.0,
            truncation_mode: TruncationMode::Tail,
            underline: false,
            strikethrough: false,
            shadow: None,
            stroke: None,
        }
    }
}

impl TextStyle {
    /// Applies these typography settings and `font`'s OpenType features onto `options`.
    pub(crate) fn apply(&self, font: &Font, options: &mut LayoutOptions) {
        options.line_limit = (self.line_limit > 0).then_some(self.line_limit);
        options.line_spacing = self.line_spacing;
        match self.line_height {
            Some(LineHeight::Exact(h)) => {
                options.line_height = Some(h);
                options.line_height_multiple = None;
            }
            Some(LineHeight::Multiple(m)) => {
                options.line_height = None;
                options.line_height_multiple = Some(m);
            }
            None => {
                options.line_height = None;
                options.line_height_multiple = None;
            }
        }
        options.tracking = self.tracking;
        options.truncation_mode = self.truncation_mode;
        options.features = font.font_features().to_vec();
    }

    /// Returns whether two styles produce different layouts (as opposed to paint-only differences
    /// like alignment, underline, or strikethrough).
    pub(crate) fn layout_differs(&self, other: &Self) -> bool {
        self.layout_key() != other.layout_key()
    }

    pub(crate) fn layout_key(&self) -> LayoutStyleKey {
        let line_height = match self.line_height {
            Some(LineHeight::Exact(v)) => (1, canonical_bits(v)),
            Some(LineHeight::Multiple(v)) => (2, canonical_bits(v)),
            None => (0, 0),
        };

        LayoutStyleKey {
            line_limit: self.line_limit,
            line_spacing: canonical_bits(self.line_spacing),
            line_height,
            tracking: canonical_bits(self.tracking),
            truncation_mode: self.truncation_mode,
        }
    }
}

/// Bit-exact key for layout-affecting typography fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LayoutStyleKey {
    line_limit: usize,
    line_spacing: u32,
    line_height: (u8, u32),
    tracking: u32,
    truncation_mode: TruncationMode,
}

fn canonical_bits(value: f32) -> u32 {
    if value.is_nan() {
        f32::NAN.to_bits()
    } else if value == 0.0 {
        0.0_f32.to_bits()
    } else {
        value.to_bits()
    }
}

/// Per-view typography overrides (falling back to environment keys when unset).
#[derive(Clone, PartialEq, Default)]
pub(crate) struct TextStyleOverrides {
    pub line_limit: Option<Prop<usize>>,
    pub alignment: Option<Prop<TextAlignment>>,
    pub line_spacing: Option<Prop<f32>>,
    pub line_height: Option<Prop<LineHeight>>,
    pub tracking: Option<Prop<f32>>,
    pub truncation_mode: Option<Prop<TruncationMode>>,
    pub underline: Option<Prop<bool>>,
    pub strikethrough: Option<Prop<bool>>,
    pub shadow: Option<Prop<TextShadow>>,
    pub stroke: Option<Prop<TextStroke>>,
}

impl TextStyleOverrides {
    pub(crate) fn resolve_prop(&self) -> Prop<TextStyle> {
        let own = self.clone();

        Prop::from_environment(move |environment: &EnvironmentValues| TextStyle {
            line_limit: match &own.line_limit {
                Some(p) => p.get(environment),
                None => environment.get::<LineLimitKey>(),
            },
            alignment: match &own.alignment {
                Some(p) => p.get(environment),
                None => environment.get::<TextAlignmentKey>(),
            },
            line_spacing: match &own.line_spacing {
                Some(p) => p.get(environment),
                None => environment.get::<LineSpacingKey>(),
            },
            line_height: match &own.line_height {
                Some(p) => Some(p.get(environment)),
                None => environment.get::<LineHeightKey>(),
            },
            tracking: match &own.tracking {
                Some(p) => p.get(environment),
                None => environment.get::<TrackingKey>(),
            },
            truncation_mode: match &own.truncation_mode {
                Some(p) => p.get(environment),
                None => environment.get::<TruncationModeKey>(),
            },
            underline: match &own.underline {
                Some(p) => p.get(environment),
                None => environment.get::<UnderlineKey>(),
            },
            strikethrough: match &own.strikethrough {
                Some(p) => p.get(environment),
                None => environment.get::<StrikethroughKey>(),
            },
            shadow: match &own.shadow {
                Some(p) => Some(p.get(environment)),
                None => environment.get::<TextShadowKey>(),
            },
            stroke: match &own.stroke {
                Some(p) => Some(p.get(environment)),
                None => environment.get::<TextStrokeKey>(),
            },
        })
    }
}

/// Per-view font overrides (family/size, weight, slant, and OpenType features) resolved on top of
/// `FontKey`.
#[derive(Clone, PartialEq, Default)]
pub(crate) struct FontOverrides {
    pub font: Option<Prop<Font>>,
    pub weight: Option<Prop<crate::text::font::Weight>>,
    pub italic: Option<Prop<bool>>,
    pub features: Vec<Prop<Vec<FontFeature>>>,
}

impl FontOverrides {
    pub(crate) fn resolve_prop(&self) -> Prop<Font> {
        let own = self.clone();

        Prop::from_environment(move |environment: &EnvironmentValues| {
            let mut font = match &own.font {
                Some(font) => font.get(environment),
                None => environment.get::<crate::text::font::FontKey>(),
            };

            if let Some(weight) = &own.weight {
                font = font.weight(weight.get(environment));
            }

            if let Some(italic) = &own.italic {
                font = font.italic(italic.get(environment));
            } else if let Some(italic) = environment.get::<ItalicKey>() {
                font = font.italic(italic);
            }

            let env_features = environment.get::<FontFeaturesKey>();
            if !env_features.is_empty() {
                font = font.features(env_features);
            }

            for prop in &own.features {
                font = font.features(prop.get(environment));
            }

            font
        })
    }
}

/// How many layouts a text view keeps: the widths a parent probes in one frame (min, ideal,
/// offered) plus the width it is drawn at.
const KEPT_LAYOUTS: usize = 6;

/// Key identifying a cached `TextLayout`.
#[derive(PartialEq, Eq)]
pub(crate) struct LayoutCacheKey<'a> {
    pub content: &'a str,
    pub font: FontId,
    pub size: u32,
    pub style: LayoutStyleKey,
    pub features: &'a [FontFeature],
    pub width: Option<u32>,
    pub epoch: u64,
}

struct KeptLayout {
    content: String,
    font: FontId,
    size: u32,
    style: LayoutStyleKey,
    features: Vec<FontFeature>,
    width: Option<u32>,
    epoch: u64,
    layout: Rc<TextLayout>,
}

/// Shared multi-slot layout cache used by both `Text` and `StyledText`.
#[derive(Default)]
pub(crate) struct LayoutCache {
    entries: RefCell<Vec<KeptLayout>>,
}

impl LayoutCache {
    pub(crate) fn clear(&self) {
        self.entries.borrow_mut().clear();
    }

    pub(crate) fn get_or_insert(
        &self,
        key: LayoutCacheKey<'_>,
        build: impl FnOnce() -> Option<TextLayout>,
    ) -> Option<Rc<TextLayout>> {
        {
            let kept = self.entries.borrow();

            if let Some(found) = kept.iter().find(|entry| {
                entry.size == key.size
                    && entry.width == key.width
                    && entry.font == key.font
                    && entry.style == key.style
                    && entry.epoch == key.epoch
                    && entry.features.as_slice() == key.features
                    && entry.content == key.content
            }) {
                return Some(found.layout.clone());
            }
        }

        let layout = Rc::new(build()?);
        let mut kept = self.entries.borrow_mut();

        kept.insert(
            0,
            KeptLayout {
                content: key.content.to_owned(),
                font: key.font,
                size: key.size,
                style: key.style,
                features: key.features.to_vec(),
                width: key.width,
                epoch: key.epoch,
                layout: layout.clone(),
            },
        );
        kept.truncate(KEPT_LAYOUTS);

        Some(layout)
    }
}

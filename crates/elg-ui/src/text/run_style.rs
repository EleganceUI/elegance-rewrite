//! How a run of text differs from the text around it, and the runs a text is made of.

use crate::text::font::{Font, Weight};
use crate::view::{IntoView, View};
use elg_paint::{Color, ShapeStyle};
use elg_render::display::RunLook;
use elg_text::FontFeature;
use std::rc::Rc;

/// The side of the square of an attachment, in ems, unless it is given.
const DEFAULT_ATTACHMENT_SIZE: f32 = 1.25;
/// The largest side of the square of an attachment, in ems.
const MAX_ATTACHMENT_SIZE: f32 = 32.0;

/// How a run of text differs from the text around it. What is not set is the text's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunStyle {
    pub weight: Option<Weight>,
    /// Slanted. Only where the family has a face that is: nothing is slanted by force.
    pub italic: bool,
    /// The family; empty is the text's own.
    pub family: String,
    pub color: Option<Color>,
    /// Fill style override (such as a gradient); takes precedence over `color` when set.
    pub fill: Option<ShapeStyle>,
    /// A rounded highlight behind the run.
    pub background: Option<Color>,
    pub underline: bool,
    pub strikethrough: bool,
    /// No line breaks inside the run. A run with a background is kept together too.
    pub keep_together: bool,
    /// OpenType font features applied to this run on top of the text's font features.
    pub features: Vec<FontFeature>,
}

#[crate::dot_helpers]
impl RunStyle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn weight(mut self, weight: impl Into<Weight>) -> Self {
        self.weight = Some(weight.into());

        self
    }

    pub fn italic(mut self, italic: bool) -> Self {
        self.italic = italic;

        self
    }

    pub fn family(mut self, family: impl Into<String>) -> Self {
        self.family = family.into();

        self
    }

    pub fn color(mut self, color: impl Into<Color>) -> Self {
        self.color = Some(color.into());
        self.fill = None;

        self
    }

    /// Sets the fill style (colour, gradient, or backdrop) of this run.
    pub fn foreground_style(mut self, style: impl Into<ShapeStyle>) -> Self {
        self.fill = Some(style.into());

        self
    }

    pub fn background(mut self, color: impl Into<Color>) -> Self {
        self.background = Some(color.into());

        self
    }

    pub fn underline(mut self, underline: bool) -> Self {
        self.underline = underline;

        self
    }

    pub fn strikethrough(mut self, strikethrough: bool) -> Self {
        self.strikethrough = strikethrough;

        self
    }

    pub fn keep_together(mut self, keep: bool) -> Self {
        self.keep_together = keep;

        self
    }

    /// Uses tabular (equal-width) figures (`tnum = 1`) for this run.
    pub fn monospaced_digits(self) -> Self {
        self.feature(FontFeature::TABULAR_FIGURES)
    }

    /// Sets an OpenType feature on this run, replacing any earlier entry with the same tag.
    pub fn feature(mut self, feature: FontFeature) -> Self {
        if let Some(existing) = self.features.iter_mut().find(|f| f.tag == feature.tag) {
            existing.value = feature.value;
        } else {
            self.features.push(feature);
        }

        self
    }

    /// Sets multiple OpenType features on this run.
    pub fn features(mut self, features: impl IntoIterator<Item = FontFeature>) -> Self {
        for feature in features {
            self = self.feature(feature);
        }

        self
    }

    /// The font of the run when the text's is `base`: the family if there is one, at the size and
    /// weight of the text, then the weight, then the slant.
    pub(crate) fn font(&self, base: &Font) -> Font {
        let mut font = if self.family.is_empty() {
            base.clone()
        } else {
            Font::custom(self.family.clone(), base.size(), base.font_weight())
        };

        if let Some(weight) = self.weight {
            font = font.weight(weight);
        }

        if self.italic {
            font = font.italic(true);
        }

        font
    }

    pub(crate) fn keeps_together(&self) -> bool {
        self.keep_together || self.background.is_some()
    }

    pub(crate) fn look(&self) -> RunLook {
        RunLook {
            fill: self
                .fill
                .clone()
                .or_else(|| self.color.map(ShapeStyle::Color)),
            background: self.background,
            underline: self.underline,
            strikethrough: self.strikethrough,
        }
    }
}

/// A stretch of the text of a field with a style of its own, given by the styler of the field.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextSpan {
    /// The first byte, and the byte after the last: a range of the text of the field.
    pub begin: usize,
    pub end: usize,
    pub style: RunStyle,
    /// What shows in the place of the range, which is then edited as one unit: the caret goes
    /// around it, and Backspace deletes it whole, as with a mention shown as a chip while the text
    /// keeps its markup. None: the range shows its own text.
    pub label: Option<String>,
}

#[crate::dot_helpers]
impl TextSpan {
    pub fn new(begin: usize, end: usize) -> Self {
        Self {
            begin,
            end,
            style: RunStyle::default(),
            label: None,
        }
    }

    pub fn style(mut self, style: RunStyle) -> Self {
        self.style = style;

        self
    }

    /// Shows `label` in the place of the range, which is edited as one unit.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());

        self
    }
}

/// A stretch of a text with a style of its own.
#[derive(Clone)]
pub struct TextRun {
    pub text: String,
    pub style: RunStyle,
    /// What a tap on the run does: the pointer pressed and let go on the run.
    pub(crate) on_tap: Option<Rc<dyn Fn()>>,
    /// A view drawn in the place of the text, in a square that is `attachment_size` ems across.
    /// The text stays what a screen reader reads, and what takes the room of the view where it is
    /// empty: a run with an attachment and no text has none.
    pub(crate) attachment: Option<View>,
    pub(crate) attachment_size: f32,
}

impl std::fmt::Debug for TextRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextRun")
            .field("text", &self.text)
            .field("style", &self.style)
            .field("on_tap", &self.on_tap.is_some())
            .field("attachment", &self.attachment.is_some())
            .finish()
    }
}

impl Default for TextRun {
    fn default() -> Self {
        Self::new("")
    }
}

#[crate::dot_helpers]
impl TextRun {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: RunStyle::default(),
            on_tap: None,
            attachment: None,
            attachment_size: DEFAULT_ATTACHMENT_SIZE,
        }
    }

    pub fn style(mut self, style: RunStyle) -> Self {
        self.style = style;

        self
    }

    /// A view in the place of the text of the run, in a square 1.25 ems across unless
    /// [`attachment_size`](Self::attachment_size) says otherwise. The run's text stays what a screen
    /// reader reads, and has to be there: the view is put where it is.
    pub fn attachment(mut self, view: impl IntoView) -> Self {
        self.attachment = Some(view.into_view());

        self
    }

    /// How many ems across the square of the attachment is. A size that is not a number is the
    /// default, and one is held to 0 up to 32.
    pub fn attachment_size(mut self, ems: f32) -> Self {
        self.attachment_size = if ems.is_finite() {
            ems.clamp(0.0, MAX_ATTACHMENT_SIZE)
        } else {
            DEFAULT_ATTACHMENT_SIZE
        };

        self
    }

    /// What a tap on the run does: the pointer is pressed on it with the left button and let go on
    /// it. A press on another run, or on none, and a release elsewhere, are not a tap.
    pub fn on_tap(mut self, action: impl FnMut() + 'static) -> Self {
        self.on_tap = Some(crate::events::callback::action(action));

        self
    }
}

impl<S: Into<String>> From<S> for TextRun {
    fn from(text: S) -> Self {
        Self::new(text)
    }
}

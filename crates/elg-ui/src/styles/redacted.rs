//! Skeleton placeholders for loading views: an environment flag and style that render text and
//! standard controls as rounded placeholder bars while preserving their measured layout.

use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::graphics::paint::DisplayList;
use crate::styles::theme::ThemeColor;
use crate::view::{IntoView, View};
use elg_geometry::{CornerRadii, Rect};
use elg_paint::{Color, ShapeStyle};
use elg_render::display::{Command, RectCommand};
use elg_text::{TextAlignment, TextLayout};

/// Whether views below render as rounded skeleton placeholders instead of live content.
pub struct RedactedKey;

impl EnvironmentKey for RedactedKey {
    type Value = bool;
    const NAME: &'static str = "elg.redacted";

    fn default_value(_: &EnvironmentValues) -> bool {
        false
    }
}

/// The fill used for redacted skeleton placeholders below. Defaults to a translucent tertiary
/// theme colour that adapts to the current theme and colour scheme.
pub struct RedactionStyleKey;

impl EnvironmentKey for RedactionStyleKey {
    type Value = ShapeStyle;
    const NAME: &'static str = "elg.redaction_style";

    fn default_value(environment: &EnvironmentValues) -> ShapeStyle {
        ShapeStyle::Color(environment.color(ThemeColor::Tertiary).with_opacity(0.35))
    }
}

/// Modifiers that replace text and standard controls with rounded skeleton placeholders while
/// content is loading.
#[crate::dot_helpers]
pub trait RedactedExt: IntoView + Sized {
    /// Renders text and standard controls inside this view as rounded skeleton placeholders while
    /// `redacted` is true, preserving their measured layout and disabling interaction.
    fn redacted(self, redacted: impl IntoProp<bool>) -> View {
        self.environment::<RedactedKey>(redacted)
    }

    /// Opts this view and its descendants out of an enclosing [`redacted`](Self::redacted)
    /// modifier so they render normally.
    fn unredacted(self) -> View {
        self.redacted(false)
    }

    /// Sets the fill style (colour or gradient) used by redacted placeholders inside this view.
    fn redaction_style(self, style: impl IntoProp<ShapeStyle>) -> View {
        self.environment::<RedactionStyleKey>(style)
    }
}

impl<V: IntoView> RedactedExt for V {}

/// Tracks whether the environment is redacted, resolving the active placeholder fill only while
/// redaction is enabled.
pub(crate) fn redaction_prop() -> Prop<Option<ShapeStyle>> {
    Prop::from_environment(|environment| {
        environment
            .get::<RedactedKey>()
            .then(|| environment.get::<RedactionStyleKey>())
    })
}

/// Default corner radius for a redacted control placeholder of `frame`.
pub(crate) fn control_placeholder_radius(frame: Rect) -> f32 {
    (frame.height * 0.25).clamp(4.0, 8.0)
}

/// Paints a single rounded skeleton placeholder rectangle covering `frame`.
pub(crate) fn paint_placeholder(
    frame: Rect,
    fill: &ShapeStyle,
    radius: f32,
    list: &mut DisplayList,
) {
    if frame.width <= 0.0 || frame.height <= 0.0 {
        return;
    }

    let radius = radius
        .min(frame.width * 0.5)
        .min(frame.height * 0.5)
        .max(0.0);

    list.commands.push(Command::Rect(RectCommand {
        rect: frame,
        radii: CornerRadii::all(radius),
        fill: fill.clone(),
        border: Color::CLEAR,
        border_width: 0.0,
    }));
}

/// Paints one rounded skeleton bar per non-empty line of `text`, matching alignment and line
/// metrics.
pub(crate) fn paint_text_placeholder(
    text: &TextLayout,
    frame: Rect,
    alignment: TextAlignment,
    fill: &ShapeStyle,
    list: &mut DisplayList,
) {
    let line_h = text.line_height();
    let bar_h = (line_h * 0.72).max(4.0).min(line_h);

    for (index, line) in text.lines().iter().enumerate() {
        let width = line.width.min(frame.width);

        if width <= 0.0 {
            continue;
        }

        let x = frame.x + text.line_offset(index, frame.width, alignment);
        let y = frame.y + text.line_top(index) + (line_h - bar_h) * 0.5;
        let radius = (bar_h * 0.35).min(width * 0.5);

        paint_placeholder(Rect::new(x, y, width, bar_h), fill, radius, list);
    }
}

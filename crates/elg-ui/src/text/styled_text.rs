//! Text in runs: stretches of one text that have a font, a colour, a background or lines of their
//! own, laid out and wrapped as one text.

use crate::environment::EnvironmentValues;
use crate::environment::prop::{IntoProp, Prop};
use crate::events::target::EventBinding;
use crate::events::{EventHandler, EventResult, PointerEvent, PointerKind, contains};
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::styles::theme::ForegroundKey;
use crate::text::font::{Font, Fonts, FontsKey, Weight};
use crate::text::run_style::TextRun;
use crate::text::typography::{
    FontOverrides, LayoutCache, LayoutCacheKey, LineHeight, TextShadowOptions, TextStyle,
    TextStyleOverrides, text_stroke_prop,
};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_paint::{Color, TextShadow};
use elg_platform::PointerButton;
use elg_reactive::untrack;
use elg_render::display::{GlyphRun, RunLook, TextLook, run_backgrounds, run_lines};
use elg_text::{
    FieldKind, FontFeature, LayoutOptions, StyledRun, TextAlignment, TextLayout, TruncationMode,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// Runs of text, each with a style of its own, in the font and the foreground colour of the
/// environment unless the style says otherwise. A new line in a run starts a paragraph, and lines
/// wrap across runs as in one text.
#[derive(Clone)]
pub struct StyledText {
    runs: Vec<TextRun>,
    font: FontOverrides,
    foreground: Option<Prop<Color>>,
    style: TextStyleOverrides,
}

#[crate::dot_helpers]
impl StyledText {
    pub fn new<R: Into<TextRun>>(runs: impl IntoIterator<Item = R>) -> Self {
        Self {
            runs: runs.into_iter().map(Into::into).collect(),
            font: FontOverrides::default(),
            foreground: None,
            style: TextStyleOverrides::default(),
        }
    }

    /// The base font of this styled text, whatever the environment says.
    pub fn font(mut self, font: impl IntoProp<Font>) -> Self {
        self.font.font = Some(font.into_prop());

        self
    }

    /// The base weight of this styled text, keeping its family and size.
    pub fn font_weight(mut self, weight: impl IntoProp<Weight>) -> Self {
        self.font.weight = Some(weight.into_prop());

        self
    }

    pub fn bold(self) -> Self {
        self.font_weight(Weight::Bold)
    }

    /// Sets whether the base font is slanted (italic).
    pub fn italic(mut self, italic: impl IntoProp<bool>) -> Self {
        self.font.italic = Some(italic.into_prop());

        self
    }

    /// Uses tabular (equal-width) figures (`tnum = 1`) on the base font.
    pub fn monospaced_digits(self) -> Self {
        self.font_feature(FontFeature::TABULAR_FIGURES)
    }

    /// Enables or configures an OpenType feature on the base font.
    pub fn font_feature(mut self, feature: impl IntoProp<FontFeature>) -> Self {
        let feature = feature.into_prop();
        let prop = Prop::from_environment(move |environment| vec![feature.get(environment)]);

        self.font.features.push(prop);

        self
    }

    /// Configures multiple OpenType features on the base font.
    pub fn font_features(mut self, features: impl IntoProp<Vec<FontFeature>>) -> Self {
        self.font.features.push(features.into_prop());

        self
    }

    /// The base foreground colour of this styled text.
    pub fn foreground_style(mut self, color: impl IntoProp<Color>) -> Self {
        self.foreground = Some(color.into_prop());

        self
    }

    /// Underlines the whole styled text while `underline` is true.
    pub fn underline(mut self, underline: impl IntoProp<bool>) -> Self {
        self.style.underline = Some(underline.into_prop());

        self
    }

    /// Strikes through the whole styled text while `strikethrough` is true.
    pub fn strikethrough(mut self, strikethrough: impl IntoProp<bool>) -> Self {
        self.style.strikethrough = Some(strikethrough.into_prop());

        self
    }

    /// Draws a shadow behind the glyphs of this styled text.
    pub fn text_shadow(mut self, shadow: impl IntoProp<TextShadow>) -> Self {
        self.style.shadow = Some(shadow.into_prop());

        self
    }

    /// Draws a shadow behind the glyphs of this styled text configured from [`TextShadowOptions`].
    pub fn text_shadow_with(
        self,
        options: impl FnOnce(TextShadowOptions) -> TextShadowOptions,
    ) -> Self {
        self.text_shadow(options(TextShadowOptions::default()).shadow)
    }

    /// Draws an outline of `color` and `width` points around the glyphs of this styled text.
    pub fn text_stroke(mut self, color: impl IntoProp<Color>, width: impl IntoProp<f32>) -> Self {
        self.style.stroke = Some(text_stroke_prop(color, width));

        self
    }

    /// Alias for [`text_stroke`](Self::text_stroke).
    pub fn text_outline(self, color: impl IntoProp<Color>, width: impl IntoProp<f32>) -> Self {
        self.text_stroke(color, width)
    }

    /// At most this many lines, cut with an ellipsis when there is more. 0 is no limit.
    pub fn line_limit(mut self, lines: impl IntoProp<usize>) -> Self {
        self.style.line_limit = Some(lines.into_prop());

        self
    }

    /// Horizontal alignment of lines within this styled text.
    pub fn multiline_text_alignment(mut self, alignment: impl IntoProp<TextAlignment>) -> Self {
        self.style.alignment = Some(alignment.into_prop());

        self
    }

    /// Extra vertical space between consecutive lines, in points.
    pub fn line_spacing(mut self, spacing: impl IntoProp<f32>) -> Self {
        self.style.line_spacing = Some(spacing.into_prop());

        self
    }

    /// Explicit line box height in points, vertically centered with symmetric half-leading.
    pub fn line_height(mut self, height: impl IntoProp<f32>) -> Self {
        let height = height.into_prop();
        self.style.line_height = Some(Prop::from_environment(move |environment| {
            LineHeight::Exact(height.get(environment))
        }));

        self
    }

    /// Multiplier applied to the font's natural line height, with symmetric half-leading.
    pub fn line_height_multiple(mut self, multiple: impl IntoProp<f32>) -> Self {
        let multiple = multiple.into_prop();
        self.style.line_height = Some(Prop::from_environment(move |environment| {
            LineHeight::Multiple(multiple.get(environment))
        }));

        self
    }

    /// Extra horizontal space between character clusters, in points.
    pub fn tracking(mut self, tracking: impl IntoProp<f32>) -> Self {
        self.style.tracking = Some(tracking.into_prop());

        self
    }

    /// Where an ellipsis is placed when this styled text exceeds its line limit or max height.
    pub fn truncation_mode(mut self, mode: impl IntoProp<TruncationMode>) -> Self {
        self.style.truncation_mode = Some(mode.into_prop());

        self
    }
}

impl IntoView for StyledText {
    fn into_view(self) -> View {
        View::new(self)
    }
}

/// What a styled text is, and what it was last laid out as: shared by its element, which draws
/// it, and its handler, which hears the taps from where the dispatcher calls it.
struct StyledData {
    runs: Vec<TextRun>,
    /// The text of every run, one after the other.
    text: String,
    /// Where each run is in `text`.
    ranges: Vec<Range<usize>>,
    font: Font,
    color: Color,
    style: TextStyle,
    fonts: Option<Fonts>,
    /// Multi-slot layout cache shared across measure, arrange, and paint width probes.
    layouts: LayoutCache,
    /// The run a tap began on.
    pressed: Option<usize>,
}

impl StyledData {
    fn new(runs: Vec<TextRun>, fonts: Option<Fonts>) -> Self {
        let mut text = String::new();
        let mut ranges = Vec::new();

        for run in &runs {
            let start = text.len();

            text.push_str(&run.text);
            ranges.push(start..text.len());
        }

        Self {
            runs,
            text,
            ranges,
            font: Font::default(),
            color: Color::BLACK,
            style: TextStyle::default(),
            fonts,
            layouts: LayoutCache::default(),
            pressed: None,
        }
    }

    /// The text laid out in `width`. None when no font is registered for it.
    fn layout(&self, width: Option<f32>) -> Option<Rc<TextLayout>> {
        let fonts = self.fonts.as_ref()?;
        let base = fonts.resolve(&self.font)?;
        let width = width.filter(|width| width.is_finite());
        let size = self.font.size();
        let epoch = fonts.library().epoch();
        let key = LayoutCacheKey {
            content: &self.text,
            font: base,
            size: size.to_bits(),
            style: self.style.layout_key(),
            features: self.font.font_features(),
            width: width.map(f32::to_bits),
            epoch,
        };

        self.layouts.get_or_insert(key, || {
            let runs: Vec<StyledRun> = self
                .runs
                .iter()
                .zip(&self.ranges)
                .map(|(run, range)| StyledRun {
                    range: range.clone(),
                    font: fonts.resolve(&run.style.font(&self.font)).unwrap_or(base),
                    keep_together: run.style.keeps_together(),
                    placeholder: run.attachment.is_some().then_some(run.attachment_size),
                    features: run.style.features.clone(),
                })
                .collect();
            let mut options = LayoutOptions::new(base, size);

            options.max_width = width;
            self.style.apply(&self.font, &mut options);

            fonts.library().layout_runs(&self.text, &runs, &options)
        })
    }
}

/// The element of a styled text.
struct StyledElement {
    data: Rc<RefCell<StyledData>>,
    binding: EventBinding,
    /// The views that stand in the place of runs, by the run, as they were made.
    attachments: Vec<(usize, ElementId)>,
    /// Those of them that have a place in the text as it is laid out now.
    shown: Vec<ElementId>,
}

/// The handler of the taps on the runs of a styled text.
struct Tapper {
    data: Rc<RefCell<StyledData>>,
}

impl Tapper {
    /// The run with a tap that is at `location` (in the window), when the text is in `frame`.
    fn run_at(&self, location: Point, frame: Rect) -> Option<usize> {
        let data = self.data.borrow();
        let layout = data.layout(Some(frame.width))?;
        let local = Point::new(location.x - frame.x, location.y - frame.y);
        let glyph = layout.glyph_at(local, frame.width, data.style.alignment)?;
        let index = (glyph.run as usize).checked_sub(1)?;

        data.runs.get(index)?.on_tap.is_some().then_some(index)
    }
}

impl EventHandler for Tapper {
    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        match event.kind {
            PointerKind::Down if event.button == PointerButton::Left => {
                let run = self.run_at(event.location, frame);

                self.data.borrow_mut().pressed = run;

                // Taken only on a run that does something; a gesture around may take it over.
                EventResult {
                    consumed: run.is_some(),
                    redraw: false,
                    cancellable: true,
                }
            }
            PointerKind::Up => {
                let pressed = self.data.borrow_mut().pressed.take();
                let released = self.run_at(event.location, frame);
                let tap = pressed
                    .filter(|run| Some(*run) == released)
                    .and_then(|run| self.data.borrow().runs[run].on_tap.clone());

                // Called after the borrow ends: the action may change the text.
                if let Some(tap) = &tap {
                    tap();
                }

                if pressed.is_some() {
                    EventResult::consumed()
                } else {
                    EventResult::NONE
                }
            }
            PointerKind::Cancel => {
                self.data.borrow_mut().pressed = None;

                EventResult::NONE
            }
            _ => EventResult::NONE,
        }
    }
}

impl ElementKind for StyledElement {
    fn name(&self) -> &'static str {
        "StyledText"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let data = self.data.borrow();

        out.detail = crate::accessibility::inspect::detail_of(&data.text);
        out.property("runs", data.runs.len().to_string());
    }

    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        let data = self.data.borrow();

        if data.text.is_empty() {
            info.hidden = true;

            return;
        }

        info.role = crate::accessibility::AccessRole::Label;
        info.label = data.text.clone();
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        self.data
            .borrow()
            .layout(proposal.width)
            .map_or_else(Size::default, |layout| layout.size())
    }

    fn text_baseline(
        &mut self,
        _: &mut Layout<'_>,
        _: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let layout = self.data.borrow().layout(proposal.width)?;

        Some(if last {
            layout.last_baseline()
        } else {
            layout.first_baseline()
        })
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame: Rect = layout.frame_of(id);
        let data = self.data.borrow();
        let Some(text) = data.layout(Some(frame.width)) else {
            return;
        };
        let Some(fonts) = &data.fonts else {
            return;
        };
        let looks: Vec<RunLook> = data.runs.iter().map(|run| run.style.look()).collect();
        let look = TextLook {
            color: data.color,
            runs: &looks,
            underline: data.style.underline,
            strikethrough: data.style.strikethrough,
            shadow: data.style.shadow,
            stroke: data.style.stroke,
        };
        let origin = Point::new(frame.x, frame.y);
        let alignment = data.style.alignment;

        // Backgrounds under the lines, and both under the glyphs.
        list.commands.extend(run_backgrounds(
            &text,
            &look,
            origin,
            frame.width,
            alignment,
        ));
        list.commands.extend(run_lines(
            &text,
            &look,
            origin,
            frame.width,
            alignment,
            list.scale,
        ));
        list.commands.extend(GlyphRun::from_layout_with(
            fonts.library(),
            &text,
            FieldKind::Multi,
            data.font.size(),
            &look,
            origin,
            frame.width,
            alignment,
            list.scale,
        ));

        // What stands in the place of text is drawn over it.
        drop(data);

        for child in self.shown.clone() {
            layout.paint(child, list);
        }
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        _id: ElementId,
        bounds: Rect,
        _proposal: ProposedSize,
    ) {
        self.shown.clear();

        let (text, alignment) = {
            let data = self.data.borrow();
            let Some(text) = data.layout(Some(bounds.width)) else {
                return;
            };
            (text, data.style.alignment)
        };

        for (run, child) in &self.attachments {
            let found = text.lines().iter().enumerate().find_map(|(line, laid)| {
                laid.glyphs
                    .iter()
                    .find(|glyph| glyph.placeholder && glyph.run as usize == run + 1)
                    .map(|glyph| (line, *glyph))
            });
            let Some((line, glyph)) = found else {
                continue;
            };

            // In the middle of the line, as wide as its room, which is a square.
            let side = glyph.advance;
            let at = Point::new(
                bounds.x + text.line_offset(line, bounds.width, alignment) + glyph.x,
                bounds.y + text.line_top(line) + (text.line_height() - side) / 2.0,
            );
            let offer = ProposedSize {
                width: Some(side),
                height: Some(side),
            };

            layout.place(*child, at, offer);
            self.shown.push(*child);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        // What stands in the place of text is over it.
        for child in self.shown.iter().rev() {
            if layout.hit_test(*child, point, path) {
                return true;
            }
        }

        contains(layout.frame_of(id), point)
    }

    fn event_binding(&self) -> Option<EventBinding> {
        let taps = self
            .data
            .borrow()
            .runs
            .iter()
            .any(|run| run.on_tap.is_some());

        taps.then(|| self.binding.clone())
    }
}

impl StyledText {
    fn color_prop(&self) -> Prop<Color> {
        let own_color = self.foreground.clone();

        Prop::from_environment(move |environment: &EnvironmentValues| match &own_color {
            Some(color) => color.get(environment),
            None => environment.get::<ForegroundKey>(),
        })
    }
}

fn runs_layout_differs(old: &[TextRun], new: &[TextRun]) -> bool {
    if old.len() != new.len() {
        return true;
    }

    old.iter().zip(new).any(|(a, b)| {
        a.text != b.text
            || a.style.family != b.style.family
            || a.style.weight != b.style.weight
            || a.style.italic != b.style.italic
            || a.style.features != b.style.features
            || a.style.keeps_together() != b.style.keeps_together()
            || a.attachment.is_some() != b.attachment.is_some()
            || a.attachment_size != b.attachment_size
    })
}

fn runs_paint_differs(old: &[TextRun], new: &[TextRun]) -> bool {
    if old.len() != new.len() {
        return true;
    }

    old.iter().zip(new).any(|(a, b)| {
        a.style.color != b.style.color
            || a.style.underline != b.style.underline
            || a.style.strikethrough != b.style.strikethrough
            || a.style.background != b.style.background
    })
}

impl ViewNode for StyledText {
    fn is_text(&self) -> bool {
        true
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let fonts = untrack(|| context.environment().get::<FontsKey>());
        let data = Rc::new(RefCell::new(StyledData::new(self.runs.clone(), fonts)));
        let handler: crate::events::target::HandlerRef =
            Rc::new(RefCell::new(Tapper { data: data.clone() }));
        let id = context.tree().insert(StyledElement {
            data,
            binding: EventBinding {
                handler,
                enabled: true,
                filtered: true,
                environment: context.environment().clone(),
            },
            attachments: Vec::new(),
            shown: Vec::new(),
        });

        crate::view::update::watch_owned_children(context, id);

        let mut attachments = Vec::new();

        for (run, own) in self.runs.iter().enumerate() {
            if let Some(view) = &own.attachment {
                let child = view.lower_owned(context);

                context.tree().attach(id, child);
                attachments.push((run, child));
            }
        }

        context
            .tree()
            .with_kind_mut(id, |element: &mut StyledElement| {
                element.attachments = attachments;
            });

        context.bind_as(
            id,
            "font",
            self.font.resolve_prop(),
            |element: &mut StyledElement, font| {
                let mut data = element.data.borrow_mut();

                if data.font == font {
                    return Change::None;
                }

                data.font = font;
                data.layouts.clear();

                Change::Layout
            },
        );

        context.bind_as(
            id,
            "typography",
            self.style.resolve_prop(),
            |element: &mut StyledElement, style| {
                let mut data = element.data.borrow_mut();

                if data.style == style {
                    return Change::None;
                }

                let relayout = data.style.layout_differs(&style);
                data.style = style;

                if relayout {
                    Change::Layout
                } else {
                    Change::Paint
                }
            },
        );

        context.bind_as(
            id,
            "color",
            self.color_prop(),
            |element: &mut StyledElement, color| {
                let mut data = element.data.borrow_mut();

                if data.color == color {
                    Change::None
                } else {
                    data.color = color;

                    Change::Paint
                }
            },
        );

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<StyledText>())
        else {
            return false;
        };

        let layout_changed = runs_layout_differs(&old.runs, &self.runs);
        let paint_changed = !layout_changed && runs_paint_differs(&old.runs, &self.runs);
        let new_fonts = untrack(|| context.environment().get::<FontsKey>());

        let old_attachments = context
            .tree()
            .with_kind_mut(id, |element: &mut StyledElement| {
                element.binding.environment = context.environment().clone();

                let mut data = element.data.borrow_mut();
                let mut text = String::new();
                let mut ranges = Vec::with_capacity(self.runs.len());

                for run in &self.runs {
                    let start = text.len();

                    text.push_str(&run.text);
                    ranges.push(start..text.len());
                }

                data.runs = self.runs.clone();
                data.text = text;
                data.ranges = ranges;
                data.fonts = new_fonts;

                if layout_changed {
                    data.layouts.clear();
                    data.pressed = None;
                } else if data.pressed.is_some_and(|index| index >= data.runs.len()) {
                    data.pressed = None;
                }

                std::mem::take(&mut element.attachments)
            });

        let Some(old_attachments) = old_attachments else {
            return false;
        };

        // Reconcile inline attachment children by run index.
        let mut old_by_run: std::collections::HashMap<usize, (ElementId, &View)> =
            std::collections::HashMap::new();

        for (run, child) in old_attachments {
            if let Some(view) = old.runs.get(run).and_then(|r| r.attachment.as_ref()) {
                old_by_run.insert(run, (child, view));
            } else {
                context.tree().remove(child);
            }
        }

        let mut next_attachments = Vec::new();
        let mut removed = Vec::new();

        for (run, own) in self.runs.iter().enumerate() {
            let Some(view) = &own.attachment else {
                continue;
            };

            if let Some((child, old_view)) = old_by_run.remove(&run) {
                let slot = context
                    .tree()
                    .children(id)
                    .iter()
                    .position(|entry| *entry == child);

                view.update_child(old_view, id, child, context);

                if let Some(current) =
                    slot.and_then(|idx| context.tree().children(id).get(idx).copied())
                {
                    if current != child {
                        removed.push(child);
                    }
                    next_attachments.push((run, current));
                } else {
                    let rebuilt = view.lower_owned(context);

                    context.tree().attach(id, rebuilt);
                    next_attachments.push((run, rebuilt));
                }
            } else {
                let child = view.lower_owned(context);

                context.tree().attach(id, child);
                next_attachments.push((run, child));
            }
        }

        for (_, (stale, _)) in old_by_run {
            removed.push(stale);
            context.tree().remove(stale);
        }

        let updated = context
            .tree()
            .update_kind::<StyledElement>(id, |element| {
                element.attachments = next_attachments;

                if !removed.is_empty() {
                    element.shown.retain(|child| !removed.contains(child));
                }

                if layout_changed {
                    Change::Layout
                } else if paint_changed {
                    Change::Paint
                } else {
                    Change::None
                }
            })
            .is_some();

        if !updated {
            return false;
        }

        let mut ok = true;

        if self.font != old.font {
            ok &= context.rebind::<StyledElement, Font>(id, "font", self.font.resolve_prop());
        }
        if self.style != old.style {
            ok &= context.rebind::<StyledElement, TextStyle>(
                id,
                "typography",
                self.style.resolve_prop(),
            );
        }
        if self.foreground != old.foreground {
            ok &= context.rebind::<StyledElement, Color>(id, "color", self.color_prop());
        }

        ok
    }
}

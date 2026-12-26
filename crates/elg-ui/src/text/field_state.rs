//! What a text field draws and measures with: the editor and the text shaped for it, where it is, how
//! far it is scrolled, and the caret that blinks. The element that draws it and the handler of its
//! events share it.

use crate::environment::clipboard::ClipboardHandle;
use crate::events::focus::FocusManager;
use crate::graphics::paint::DisplayList;
use crate::text::editor::{Editor, Geometry, Stop, TextSelection};
use crate::text::font::{Font, Fonts};
use crate::text::run_style::{RunStyle, TextSpan};
use crate::tree::{ElementId, WeakTreeRef};
use elg_core::seconds_now;
use elg_geometry::{CornerRadii, LayoutDirection, Point, ProposedSize, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_reactive::Binding;
use elg_render::display::{
    Clip, Command, GlyphRun, RectCommand, RunLook, TextLook, run_backgrounds, run_lines,
};
use elg_text::{
    FieldKind, FontId, LayoutOptions, StyledRun, TextAlignment, TextDirection, TextLayout,
};
use std::ops::Range;
use std::rc::Rc;

/// How long the caret is shown, and then hidden, while it blinks, in seconds.
const BLINK_HALF_PERIOD: f64 = 0.53;

/// What styles the text of a field: the stretches of it that have a style of their own.
pub(crate) type Styler = Rc<dyn Fn(&str) -> Vec<TextSpan>>;

/// What a shaped text was made from: the text, the font, the width, the styles, the font library
/// epoch, and the layout direction.
type ShapeKey = (String, Font, Option<u32>, u64, u64, LayoutDirection);

/// The text as it is shown, and shaped for a width.
struct Shaped {
    shown: String,
    layout: TextLayout,
    /// What it was made from.
    key: ShapeKey,
}

/// The sizes the tokens give.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FieldMetrics {
    pub caret_width: f32,
    pub min_width: f32,
    pub underline: f32,
    pub underline_offset: f32,
}

impl Default for FieldMetrics {
    fn default() -> Self {
        Self {
            caret_width: 1.5,
            min_width: 40.0,
            underline: 1.0,
            underline_offset: 2.0,
        }
    }
}

/// The colours a field draws in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FieldColors {
    pub text: Color,
    pub placeholder: Color,
    pub disabled_text: Color,
    pub tint: Color,
    pub selection: Color,
}

impl Default for FieldColors {
    fn default() -> Self {
        Self {
            text: Color::BLACK,
            placeholder: Color::BLACK,
            disabled_text: Color::BLACK,
            tint: Color::BLACK,
            selection: Color::BLACK,
        }
    }
}

pub(crate) struct FieldState {
    pub editor: Editor,
    pub binding: Binding<String>,
    pub selection_binding: Option<Binding<TextSelection>>,
    /// Whether `last_synced_selection` has been initialized from or written to `selection_binding`.
    pub has_synced_selection: bool,
    pub last_synced_selection: TextSelection,
    pub placeholder: String,
    pub font: Font,
    pub layout_direction: LayoutDirection,
    pub fonts: Option<Fonts>,
    pub colors: FieldColors,
    pub metrics: FieldMetrics,
    pub enabled: bool,
    pub clipboard: ClipboardHandle,
    pub focus: Option<FocusManager>,
    pub tree: Option<WeakTreeRef>,
    pub field_id: Option<ElementId>,
    pub editor_id: Option<ElementId>,
    /// Set when the caret moved or text changed and enclosing scroll views should reveal the caret
    /// after the next layout pass.
    pub pending_reveal: bool,
    /// Says which stretches of the text are styled, if the app wants any.
    pub styler: Option<Styler>,
    /// The spans the styler gave for `styled_text`, cleaned: in text order, inside the text and
    /// not overlapping, one to each run of the layout.
    spans: Vec<Styled>,
    /// The text the spans are for. None before the styler ran.
    styled_text: Option<String>,
    /// Counts the changes of the spans, so that a layout made from others is made again.
    spans_generation: u64,

    shaped: Option<Shaped>,
    /// Whether `editor`'s geometry matches the current `shaped` layout and spans.
    geometry_fresh: bool,
    placeholder_shaped: Option<Shaped>,
    /// The width that lines wrap at, as of the last arrangement; none for a single line.
    wrap_width: Option<f32>,
    /// Where the text is, from the last arrangement.
    pub frame: Rect,
    pub scroll: Point,
    revealed_caret: usize,
    revealed_height: f32,
    pub focused: bool,
    blink_start: f64,
    /// Where the text is put and where the caret is across it, for the input method.
    pub input_area: Option<(Rect, f32)>,
}

impl FieldState {
    pub fn new(area: bool, binding: Binding<String>, clipboard: ClipboardHandle) -> Self {
        Self {
            editor: Editor::new(area),
            binding,
            selection_binding: None,
            has_synced_selection: false,
            last_synced_selection: TextSelection::default(),
            placeholder: String::new(),
            font: Font::default(),
            layout_direction: LayoutDirection::LeftToRight,
            fonts: None,
            colors: FieldColors::default(),
            metrics: FieldMetrics::default(),
            enabled: true,
            clipboard,
            focus: None,
            tree: None,
            field_id: None,
            editor_id: None,
            pending_reveal: false,
            styler: None,
            spans: Vec::new(),
            styled_text: None,
            spans_generation: 0,
            shaped: None,
            geometry_fresh: false,
            placeholder_shaped: None,
            wrap_width: None,
            frame: Rect::default(),
            scroll: Point::default(),
            revealed_caret: usize::MAX,
            revealed_height: -1.0,
            focused: false,
            blink_start: 0.0,
            input_area: None,
        }
    }

    pub fn size(&self) -> f32 {
        self.font.size()
    }

    /// The caret shows right after any change.
    pub fn restart_blink(&mut self) {
        self.blink_start = seconds_now();
    }

    // --- What is shown ---

    /// What the field shows for the text: bullets for a secret, and the text of the input method at
    /// the caret.
    fn shown(&self) -> String {
        if self.editor.is_secure() {
            return self.editor.shown();
        }

        let labelled = self.labelled_text();

        if !self.editor.composing() {
            return labelled;
        }

        let at = self.labelled(self.editor.caret()).min(labelled.len());

        format!(
            "{}{}{}",
            &labelled[..at],
            self.editor.composition(),
            &labelled[at..]
        )
    }

    /// The labels of the spans that have one.
    fn labels(&self) -> impl Iterator<Item = &Styled> {
        let labelled = !self.editor.is_secure();

        self.spans
            .iter()
            .filter(move |span| labelled && span.label.is_some())
    }

    /// The text with each labelled range replaced by its label, before any composition.
    fn labelled_text(&self) -> String {
        let text = self.editor.text();
        let mut shown = String::with_capacity(text.len());
        let mut done = 0;

        for span in self.labels() {
            if span.range.end > text.len() || span.range.start < done {
                continue;
            }

            shown.push_str(&text[done..span.range.start]);
            shown.push_str(span.label.as_deref().unwrap_or_default());

            done = span.range.end;
        }

        shown.push_str(&text[done..]);

        shown
    }

    /// Where the text at `byte` is in the text with the labels in place, before any composition. A
    /// byte inside a labelled range is at the start of its label.
    fn labelled(&self, byte: usize) -> usize {
        let mut shift = 0_isize;

        for span in self.labels() {
            let label = span.label.as_deref().unwrap_or_default().len() as isize;

            if span.range.end <= byte {
                shift += label - span.range.len() as isize;
            } else if span.range.start < byte {
                return (span.range.start as isize + shift) as usize;
            } else {
                break;
            }
        }

        (byte as isize + shift).max(0) as usize
    }

    /// Where the text at `byte` is in what is shown.
    fn to_shown(&self, byte: usize) -> usize {
        if self.editor.is_secure() {
            let characters = self.editor.text()[..byte].chars().count();

            return characters * crate::text::editor::BULLET.len_utf8();
        }

        let labelled = self.labelled(byte);

        if self.editor.composing() && byte > self.editor.caret() {
            labelled + self.editor.composition().len()
        } else {
            labelled
        }
    }

    /// Clears cached styled spans so a new or removed styler takes effect on the next layout.
    pub fn invalidate_styles(&mut self) {
        if self.styler.is_none() && !self.spans.is_empty() {
            self.spans.clear();
            self.spans_generation += 1;
        }

        self.styled_text = None;
    }

    // --- Styles ---

    /// Asks the styler for the spans of the text, when it is not the text they are for. What the
    /// styler throws is the app's to handle, and leaves the text unstyled.
    fn restyle(&mut self) {
        if self.editor.is_secure() {
            if !self.spans.is_empty() {
                self.spans.clear();
                self.spans_generation += 1;
            }

            self.styled_text = None;

            return;
        }

        let Some(styler) = self.styler.clone() else {
            return;
        };

        let text = self.editor.text();

        if self.styled_text.as_deref() == Some(text) {
            return;
        }

        let text = text.to_owned();
        let mut given = Vec::new();

        elg_core::run_app_code(elg_core::AppCode::Callback, || given = styler(&text));

        let spans = clean_spans(&text, given);

        if spans != self.spans {
            self.spans = spans;
            self.spans_generation += 1;
        }

        self.styled_text = Some(text);
    }

    /// The runs of the spans in what is shown: a span that begins at or after the text of an input
    /// method is moved by it, and one that goes past its place grows by it.
    fn runs(&self, base: FontId) -> Vec<StyledRun> {
        if self.editor.is_secure() {
            return Vec::new();
        }

        let Some(fonts) = &self.fonts else {
            return Vec::new();
        };
        let composing = self.editor.composing() && !self.editor.is_secure();
        let (caret, length) = (self.editor.caret(), self.editor.composition().len());

        self.spans
            .iter()
            .map(|span| {
                let (range, style) = (&span.range, &span.style);
                let (first, last) = (self.labelled(range.start), self.labelled(range.end));
                let begin = if composing && range.start >= caret {
                    first + length
                } else {
                    first
                };
                let end = if composing && range.end > caret {
                    last + length
                } else {
                    last
                };

                StyledRun {
                    range: begin..end,
                    font: fonts.resolve(&style.font(&self.font)).unwrap_or(base),
                    keep_together: style.keeps_together(),
                    placeholder: None,
                    features: style.features.clone(),
                }
            })
            .collect()
    }

    // --- Shaping ---

    /// The text shaped for `width`, made again only when what it is made from changed.
    /// Returns `(ready, rebuilt)`.
    fn shape_checked(&mut self, width: Option<f32>) -> (bool, bool) {
        self.restyle();

        let font_epoch = self.fonts.as_ref().map_or(0, |f| f.library().epoch());
        let width_bits = width.map(f32::to_bits);
        let shown = self.shown();

        if let Some(shaped) = &self.shaped
            && shaped.key.0 == shown
            && shaped.key.1 == self.font
            && shaped.key.2 == width_bits
            && shaped.key.3 == self.spans_generation
            && shaped.key.4 == font_epoch
            && shaped.key.5 == self.layout_direction
        {
            return (true, false);
        }

        let key = (
            shown.clone(),
            self.font.clone(),
            width_bits,
            self.spans_generation,
            font_epoch,
            self.layout_direction,
        );

        let Some(shaped) = self.shape_text(shown, width, key, true) else {
            self.shaped = None;
            self.geometry_fresh = false;

            return (false, true);
        };

        self.shaped = Some(shaped);
        self.geometry_fresh = false;

        (true, true)
    }

    /// The text shaped for `width`, made again only when what it is made from changed.
    fn shape(&mut self, width: Option<f32>) -> bool {
        self.shape_checked(width).0
    }

    fn shape_text(
        &self,
        shown: String,
        width: Option<f32>,
        key: ShapeKey,
        styled: bool,
    ) -> Option<Shaped> {
        let fonts = self.fonts.as_ref()?;
        let font = fonts.resolve(&self.font)?;
        let mut options = LayoutOptions::new(font, self.size());

        options.max_width = width;
        options.features = self.font.font_features().to_vec();
        options.direction = if self.layout_direction.is_rtl() {
            TextDirection::RightToLeft
        } else {
            TextDirection::Auto
        };

        let runs = if styled { self.runs(font) } else { Vec::new() };
        let layout = fonts.library().layout_runs(&shown, &runs, &options)?;

        Some(Shaped { shown, layout, key })
    }

    fn shape_placeholder(&mut self) {
        let font_epoch = self.fonts.as_ref().map_or(0, |f| f.library().epoch());

        if let Some(shaped) = &self.placeholder_shaped
            && shaped.key.0 == self.placeholder
            && shaped.key.1 == self.font
            && shaped.key.2.is_none()
            && shaped.key.3 == 0
            && shaped.key.4 == font_epoch
            && shaped.key.5 == self.layout_direction
        {
            return;
        }

        let key = (
            self.placeholder.clone(),
            self.font.clone(),
            None,
            0,
            font_epoch,
            self.layout_direction,
        );

        self.placeholder_shaped = self.shape_text(self.placeholder.clone(), None, key, false);
    }

    /// The height of a line.
    fn line_height(&self) -> f32 {
        self.shaped
            .as_ref()
            .map(|shaped| shaped.layout.line_height())
            .filter(|height| *height > 0.0)
            .unwrap_or(self.size() * 1.36)
    }

    /// The width that lines wrap at in a frame `width` wide, if they do.
    fn wrap_for(&self, width: f32) -> Option<f32> {
        self.editor
            .multiline()
            .then(|| (width - self.metrics.caret_width).max(1.0))
    }

    /// Tells the editor where the caret can stop, from the text as it is shaped now.
    pub fn refresh_geometry(&mut self) {
        let wrap = self.wrap_width;

        if !self.shape(wrap) {
            return;
        }

        let Some(shaped) = &self.shaped else {
            return;
        };

        let comp_len = self.editor.composition().len();
        let comp_at = if comp_len == 0 {
            0
        } else {
            self.labelled(self.editor.caret())
        };

        // Precompute labelled span intervals once and merge in O(N + M) with caret stops (which
        // are sorted in ascending byte order).
        let mut labelled_spans: Vec<(usize, usize, usize, usize, isize)> = Vec::new();
        let mut shift = 0_isize;
        for span in self.labels() {
            let label_len = span.label.as_deref().unwrap_or_default().len();
            let begin = (span.range.start as isize + shift) as usize;
            let end = begin + label_len;
            let next_shift = shift + label_len as isize - span.range.len() as isize;
            labelled_spans.push((begin, end, span.range.start, span.range.end, shift));
            shift = next_shift;
        }

        let caret_stops = shaped.layout.caret_stops();
        let mut stops: Vec<Stop> = Vec::with_capacity(caret_stops.len());

        if self.editor.is_secure() {
            let bullet_len = crate::text::editor::BULLET.len_utf8();
            let text = self.editor.text();
            let mut char_bytes: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();

            char_bytes.push(text.len());

            for stop in caret_stops {
                let index = (stop.byte / bullet_len).min(char_bytes.len().saturating_sub(1));

                stops.push(Stop {
                    byte: char_bytes[index],
                    x: stop.x,
                    line: stop.line,
                });
            }

            let lines = shaped.layout.lines().len().max(1);

            self.editor.set_geometry(Geometry { stops, lines });
            self.geometry_fresh = true;

            return;
        }

        let mut span_cursor = 0;

        for stop in caret_stops {
            // Not inside the text of an input method, and not inside a label, which is one unit.
            let plain = if comp_len == 0 || stop.byte <= comp_at {
                stop.byte
            } else if stop.byte >= comp_at + comp_len {
                stop.byte - comp_len
            } else {
                continue;
            };

            while span_cursor < labelled_spans.len() && plain >= labelled_spans[span_cursor].1 {
                span_cursor += 1;
            }

            let byte = if let Some(&(begin, end, orig_start, _orig_end, before_shift)) =
                labelled_spans.get(span_cursor)
            {
                if plain > begin && plain < end {
                    // Inside a label: skip stop.
                    continue;
                }
                if plain == begin {
                    orig_start
                } else {
                    (plain as isize - before_shift).max(0) as usize
                }
            } else {
                (plain as isize - shift).max(0) as usize
            };

            stops.push(Stop {
                byte,
                x: stop.x,
                line: stop.line,
            });
        }

        let lines = shaped.layout.lines().len().max(1);

        self.editor.set_geometry(Geometry { stops, lines });
        self.geometry_fresh = true;
    }

    // --- Layout ---

    pub fn measure(&mut self, proposal: ProposedSize) -> Size {
        self.shape_placeholder();

        let multiline = self.editor.multiline();
        let caret_width = self.metrics.caret_width;

        // The width of the text on a line, wherever it is wrapped.
        self.shape(None);

        let natural_text = self
            .shaped
            .as_ref()
            .map_or(0.0, |shaped| shaped.layout.width());
        let natural_placeholder = self
            .placeholder_shaped
            .as_ref()
            .map_or(0.0, |shaped| shaped.layout.width());
        let natural = natural_text
            .max(natural_placeholder)
            .max(self.metrics.min_width)
            + caret_width;
        let width = proposal.width.filter(|w| w.is_finite()).unwrap_or(natural);
        let line_height = self.line_height();

        if !multiline {
            return Size::new(width, line_height);
        }

        let wrap = self.wrap_for(width);

        self.shape(wrap);

        let lines = self
            .shaped
            .as_ref()
            .map_or(1, |shaped| shaped.layout.lines().len().max(1));
        let content = line_height * lines as f32;

        if self.editor.is_area() {
            let height = proposal.height.filter(|h| h.is_finite()).unwrap_or(content);

            return Size::new(width, height);
        }

        let shown = lines.clamp(1, self.editor.max_lines());

        Size::new(width, line_height * shown as f32)
    }

    /// The caret stop of what is shown at `byte`: where it is and on which line.
    fn stop_at(&self, byte: usize) -> (f32, usize) {
        let Some(shaped) = &self.shaped else {
            return (0.0, 0);
        };
        let stops = shaped.layout.caret_stops();
        let stop = stops
            .iter()
            .find(|stop| stop.byte == byte)
            .or_else(|| stops.iter().rev().find(|stop| stop.byte < byte))
            .or(stops.first());

        stop.map_or((0.0, 0), |stop| (stop.x, stop.line))
    }

    /// The caret as it is drawn: in what is shown, at the composition's cursor while composing.
    fn caret_stop(&self) -> (usize, f32, usize) {
        let mut byte = self.to_shown(self.editor.caret());

        if self.editor.composing() {
            byte += self.editor.composition_cursor();
        }

        let (x, line) = self.stop_at(byte);

        (byte, x, line)
    }

    /// Places the text in `frame`: shapes it for the width, scrolls to keep the caret in sight and
    /// tells where the input method is to look.
    pub fn arranged(&mut self, frame: Rect) {
        self.frame = frame;
        self.wrap_width = self.wrap_for(frame.width);

        let wrap = self.wrap_width;

        let (_, rebuilt) = self.shape_checked(wrap);
        if rebuilt || !self.geometry_fresh {
            self.refresh_geometry();
        }

        let line_height = self.line_height();
        let (caret_byte, caret_x, caret_line) = self.caret_stop();
        let content_width = self
            .shaped
            .as_ref()
            .map_or(0.0, |shaped| shaped.layout.width());
        let lines = self
            .shaped
            .as_ref()
            .map_or(1, |shaped| shaped.layout.lines().len().max(1));

        if self.editor.multiline() {
            self.scroll.x = 0.0;

            let content = lines as f32 * line_height;
            let top = caret_line as f32 * line_height;

            // The caret's line is kept in sight when the caret moved or the field changed, and
            // otherwise stays where the wheel put it.
            if caret_byte != self.revealed_caret || frame.height != self.revealed_height {
                if top < self.scroll.y {
                    self.scroll.y = top;
                } else if top + line_height > self.scroll.y + frame.height {
                    self.scroll.y = top + line_height - frame.height;
                }

                self.revealed_caret = caret_byte;
                self.revealed_height = frame.height;
            }

            self.scroll.y = self.scroll.y.clamp(0.0, (content - frame.height).max(0.0));
        } else {
            self.scroll.y = 0.0;

            let room = (frame.width - self.metrics.caret_width).max(0.0);

            if content_width <= room {
                self.scroll.x = 0.0;
            } else {
                if caret_x - self.scroll.x < 0.0 {
                    self.scroll.x = caret_x;
                } else if caret_x - self.scroll.x > room {
                    self.scroll.x = caret_x - room;
                }

                self.scroll.x = self.scroll.x.max(0.0).min((content_width - room).max(0.0));
            }
        }

        let area = Rect::new(
            frame.x,
            frame.y + caret_line as f32 * line_height - self.scroll.y,
            frame.width,
            line_height,
        );

        self.input_area = Some((area, caret_x - self.scroll.x));
    }

    /// The active caret rectangle in the coordinate space the editor was laid out in.
    pub fn caret_rect(&self) -> Option<Rect> {
        if self.frame.width <= 0.0 && self.frame.height <= 0.0 {
            return None;
        }

        let (_, caret_x, caret_line) = self.caret_stop();
        let line_height = self.line_height();

        Some(Rect::new(
            self.frame.x + caret_x - self.scroll.x,
            self.frame.y + caret_line as f32 * line_height - self.scroll.y,
            self.metrics.caret_width.max(1.0),
            line_height,
        ))
    }

    /// Scrolls through lines the wheel shows, if there are more than fit.
    pub fn scroll_by(&mut self, dy: f32) -> bool {
        if !self.editor.multiline() || dy == 0.0 || !dy.is_finite() {
            return false;
        }

        let lines = self
            .shaped
            .as_ref()
            .map_or(1, |shaped| shaped.layout.lines().len().max(1));
        let content = lines as f32 * self.line_height();
        let to = (self.scroll.y + dy).clamp(0.0, (content - self.frame.height).max(0.0));

        if to == self.scroll.y {
            return false;
        }

        self.scroll.y = to;

        true
    }

    // --- Where a point is ---

    /// The place in the text nearest `point`, which is in the window.
    pub fn byte_at(&self, point: Point) -> usize {
        let x = point.x - self.frame.x + self.scroll.x;
        let y = point.y - self.frame.y + self.scroll.y;
        let line_height = self.line_height();
        let last = self.editor.geometry().lines.saturating_sub(1);
        let line = if y.is_nan() || line_height <= 0.0 {
            0
        } else {
            ((y / line_height).floor().max(0.0) as usize).min(last)
        };

        self.editor
            .geometry()
            .byte_on_line(line, x, self.editor.caret())
    }

    // --- Painting ---

    /// Adds what the field draws in `frame` to `list`: the selection, the text or the placeholder, the
    /// underline of what an input method composes, and the caret, clipped to the frame.
    pub fn paint(&mut self, list: &mut DisplayList, frame: Rect) {
        self.arranged(frame);
        self.shape_placeholder();

        let metrics = self.metrics;
        let colors = self.colors;
        let origin = Point::new(frame.x - self.scroll.x, frame.y - self.scroll.y);
        let line_height = self.line_height();
        let size = self.size();
        let mut children: Vec<Command> = Vec::new();
        let looks: Vec<RunLook> = if self.editor.is_secure() {
            Vec::new()
        } else {
            self.spans.iter().map(|span| span.style.look()).collect()
        };

        // The backgrounds of styled runs are under the selection, which is under the text.
        if let Some(shaped) = &self.shaped
            && !looks.is_empty()
            && !self.editor.text().is_empty()
        {
            let look = TextLook::with_runs(colors.text, &looks);

            children.extend(run_backgrounds(
                &shaped.layout,
                &look,
                origin,
                frame.width,
                TextAlignment::Leading,
            ));
        }

        if self.focused && !self.editor.composing() && self.editor.has_selection() {
            self.paint_selection(&mut children, origin, frame.width);
        }

        if self.editor.text().is_empty() && !self.editor.composing() {
            self.paint_text(
                self.placeholder_shaped.as_ref(),
                (colors.placeholder, &[]),
                origin,
                list.scale,
                &mut children,
            );
        } else {
            let color = if self.enabled {
                colors.text
            } else {
                colors.disabled_text
            };

            self.paint_text(
                self.shaped.as_ref(),
                (color, &looks),
                origin,
                list.scale,
                &mut children,
            );
        }

        if self.editor.composing() {
            let at = self.to_shown(self.editor.caret());
            let (start_x, start_line) = self.stop_at(at);
            let (end_x, end_line) = self.stop_at(at + self.editor.composition().len());

            if start_line == end_line {
                let ascent = self
                    .shaped
                    .as_ref()
                    .map_or(size, |shaped| shaped.layout.ascent());
                let y =
                    origin.y + start_line as f32 * line_height + ascent + metrics.underline_offset;
                let snapped = (y * list.scale).round() / list.scale.max(f32::MIN_POSITIVE);

                children.push(solid(
                    Rect::new(
                        origin.x + start_x,
                        snapped,
                        end_x - start_x,
                        metrics.underline,
                    ),
                    if self.enabled {
                        colors.text
                    } else {
                        colors.disabled_text
                    },
                ));
            }
        }

        let selecting = self.editor.has_selection() && !self.editor.composing();

        if self.focused && self.enabled && !selecting {
            let (_, caret_x, caret_line) = self.caret_stop();
            let elapsed = (seconds_now() - self.blink_start).max(0.0);
            let phase = (elapsed / BLINK_HALF_PERIOD).floor();

            if phase as i64 % 2 == 0 {
                let x = origin.x + caret_x;
                let x = (x * list.scale).round() / list.scale.max(f32::MIN_POSITIVE);

                children.push(solid(
                    Rect::new(
                        x,
                        origin.y + caret_line as f32 * line_height,
                        metrics.caret_width,
                        line_height,
                    ),
                    colors.tint,
                ));
            }

            // Another frame when the caret shows or hides next.
            list.wake_at(self.blink_start + (phase + 1.0) as f64 * BLINK_HALF_PERIOD);
        }

        let clip = Rect::new(
            frame.x - metrics.caret_width,
            frame.y,
            frame.width + 2.0 * metrics.caret_width,
            frame.height,
        );

        list.commands.push(Command::Clip(Clip {
            rect: clip,
            radii: CornerRadii::all(0.0),
            children,
        }));
    }

    fn paint_selection(&self, children: &mut Vec<Command>, origin: Point, width: f32) {
        let Some(shaped) = &self.shaped else {
            return;
        };

        let (start, end) = self.editor.selection();
        let rects = shaped.layout.selection_rects(
            self.to_shown(start),
            self.to_shown(end),
            &shaped.shown,
            width,
            TextAlignment::Leading,
            self.size(),
        );

        for rect in rects {
            children.push(solid(
                Rect::new(
                    origin.x + rect.x,
                    origin.y + rect.y,
                    rect.width,
                    rect.height,
                ),
                self.colors.selection,
            ));
        }
    }

    fn paint_text(
        &self,
        shaped: Option<&Shaped>,
        (color, looks): (Color, &[RunLook]),
        origin: Point,
        scale: f32,
        children: &mut Vec<Command>,
    ) {
        let (Some(shaped), Some(fonts)) = (shaped, &self.fonts) else {
            return;
        };

        let look = TextLook::with_runs(color, looks);

        children.extend(run_lines(
            &shaped.layout,
            &look,
            origin,
            self.frame.width,
            TextAlignment::Leading,
            scale,
        ));
        children.extend(GlyphRun::from_layout_with(
            fonts.library(),
            &shaped.layout,
            FieldKind::Multi,
            self.size(),
            &look,
            origin,
            self.frame.width,
            TextAlignment::Leading,
            scale,
        ));
    }

    /// Where the tree can be told that the field changed.
    pub fn tree(&self) -> Option<crate::tree::TreeRef> {
        self.tree.as_ref().and_then(WeakTreeRef::upgrade)
    }
}

/// A rectangle filled with `color`, with square corners.
fn solid(rect: Rect, color: Color) -> Command {
    Command::Rect(RectCommand {
        rect,
        radii: CornerRadii::all(0.0),
        fill: ShapeStyle::Color(color),
        border: Color::CLEAR,
        border_width: 0.0,
    })
}

/// The state that the element and the handler of a field share.
pub(crate) type Shared = Rc<std::cell::RefCell<FieldState>>;

/// A stretch of the text with its style, and the label that shows in its place if it has one.
#[derive(Debug, Clone, PartialEq)]
struct Styled {
    range: Range<usize>,
    style: RunStyle,
    label: Option<String>,
}

/// The spans a styler gave, as they will be used: sorted by where they begin, cut back to the text
/// and to the characters in it, and without the ones that are empty or begin inside the one before.
fn clean_spans(text: &str, given: Vec<TextSpan>) -> Vec<Styled> {
    let inside = |byte: usize| {
        let mut byte = byte.min(text.len());

        while !text.is_char_boundary(byte) {
            byte -= 1;
        }

        byte
    };
    let mut spans: Vec<Styled> = given
        .into_iter()
        .map(|span| Styled {
            range: inside(span.begin)..inside(span.end),
            style: span.style,
            label: span.label,
        })
        .filter(|span| span.range.start < span.range.end)
        .collect();

    spans.sort_by_key(|span| span.range.start);

    let mut kept: Vec<Styled> = Vec::new();

    for span in spans {
        if kept
            .last()
            .is_none_or(|before| span.range.start >= before.range.end)
        {
            kept.push(span);
        }
    }

    kept
}

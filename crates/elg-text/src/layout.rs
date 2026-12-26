//! Laying text out: paragraphs, wrapping, the line limit and its ellipsis, alignment, and where the
//! caret can go.
//!
//! Every distance is in points. Lines are numbered from the top; x is measured from the start of a
//! line before alignment moves it.

use crate::bidi::{BidiClass, BidiParagraph, TextDirection, reorder_line};
use crate::styled::{self, CleanRun, Shaped};
use crate::wrap::{BreakGlyph, FIT_TOLERANCE, LineRange, breaks_anywhere, trimmed_width, wrap};
use crate::{FontFeature, FontId, FontLibrary, ShapedGlyph, StyledRun};
use elg_geometry::{Point, Rect, Size};

/// Where the lines of a text sit within its frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlignment {
    /// Against the leading edge.
    #[default]
    Leading,
    /// Centered.
    Center,
    /// Against the trailing edge.
    Trailing,
}

impl TextAlignment {
    fn fraction(self) -> f32 {
        self.fraction_in(false)
    }

    /// Resolves leading and trailing against `rtl`, returning physical-LTR `TextAlignment`
    /// (`Leading` is left, `Trailing` is right).
    pub const fn resolved_in(self, rtl: bool) -> Self {
        match (self, rtl) {
            (Self::Leading, true) => Self::Trailing,
            (Self::Trailing, true) => Self::Leading,
            (other, _) => other,
        }
    }

    /// Fraction across the line width (0.0 is physical left, 1.0 is physical right) for `rtl`.
    pub const fn fraction_in(self, rtl: bool) -> f32 {
        match self.resolved_in(rtl) {
            Self::Leading => 0.0,
            Self::Center => 0.5,
            Self::Trailing => 1.0,
        }
    }
}

/// Where an ellipsis is placed when text is cut to fit a line limit or maximum height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TruncationMode {
    /// Cut at the end of the last visible line (`"hello wor…"`).
    #[default]
    Tail,
    /// Cut in the middle, keeping the start and the end (`"hello…world"`).
    Middle,
    /// Cut at the start, keeping the end (`"…lo world"`).
    Head,
}

/// What to lay out text with.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutOptions {
    pub font: FontId,
    /// The size in points.
    pub size: f32,
    /// The width lines wrap at; `None` means no wrapping.
    pub max_width: Option<f32>,
    /// The height that bounds the number of lines; lines past it are cut with an ellipsis.
    pub max_height: Option<f32>,
    /// The most lines to show; `None` or 0 means no limit.
    pub line_limit: Option<usize>,
    /// Extra vertical space added between consecutive lines, in points. Non-finite or negative
    /// values are treated as 0.
    pub line_spacing: f32,
    /// Explicit line box height in points, centered vertically with symmetric half-leading.
    /// `None` uses `line_height_multiple` or the font's natural line height. Non-finite or
    /// negative values are ignored.
    pub line_height: Option<f32>,
    /// Multiplier applied to the font's natural line height when `line_height` is `None`.
    /// Non-finite or non-positive values are ignored.
    pub line_height_multiple: Option<f32>,
    /// Extra horizontal space between clusters, in points. Positive widens, negative tightens.
    /// Non-finite values are treated as 0.
    pub tracking: f32,
    /// Where text is truncated when it exceeds `line_limit` or `max_height`.
    pub truncation_mode: TruncationMode,
    /// OpenType font features passed to shaping.
    pub features: Vec<FontFeature>,
    /// Base paragraph direction for bidirectional text layout.
    pub direction: TextDirection,
}

impl LayoutOptions {
    /// Options for `font` at `size` with no width, height or line limit.
    pub fn new(font: FontId, size: f32) -> Self {
        Self {
            font,
            size,
            max_width: None,
            max_height: None,
            line_limit: None,
            line_spacing: 0.0,
            line_height: None,
            line_height_multiple: None,
            tracking: 0.0,
            truncation_mode: TruncationMode::Tail,
            features: Vec::new(),
            direction: TextDirection::Auto,
        }
    }
}

/// A glyph placed on a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaidGlyph {
    /// The font the glyph is in: the text's own, or a fallback.
    pub font: FontId,
    /// The glyph index in the font.
    pub glyph: u32,
    /// Byte offset in the text of the cluster it belongs to.
    pub cluster: usize,
    /// The pen position on the line.
    pub x: f32,
    /// Offset of the glyph from the pen, to the right.
    pub x_offset: f32,
    /// Offset of the glyph from the pen, upward.
    pub y_offset: f32,
    /// How far the pen moves after it.
    pub advance: f32,
    /// Whether it is a space or tab.
    pub is_space: bool,
    /// The run it is in: 0 outside every run, else one more than the place of the run in the list
    /// that [`FontLibrary::layout_runs`] was given. A run that was left out keeps its number free.
    pub run: u32,
    /// Whether it is the room of what a run stands for, and has nothing to draw.
    pub placeholder: bool,
    /// Resolved UAX #9 bidirectional embedding level (even = LTR, odd = RTL).
    pub bidi_level: u8,
}

/// One line of laid-out text.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The glyphs, including spaces that hang at the end of a wrapped line.
    pub glyphs: Vec<LaidGlyph>,
    /// The width without hanging spaces, with the ellipsis if there is one.
    pub width: f32,
    /// The ellipsis drawn after the glyphs, when the line limit cut the text here.
    pub ellipsis: Vec<LaidGlyph>,
    /// The byte offset where the line's text ends: the next line's text, or the end of the
    /// paragraph.
    pub end_byte: usize,
}

/// A place the caret can stop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaretStop {
    /// The byte offset in the text.
    pub byte: usize,
    /// The distance from the start of the line.
    pub x: f32,
    pub line: usize,
}

/// Text laid out in a font at a size.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    lines: Vec<Line>,
    stops: Vec<CaretStop>,
    ascent: f32,
    font_ascent: f32,
    line_height: f32,
    line_spacing: f32,
    text_len: usize,
    rtl: bool,
}

type EllipsisKey = (u64, u32, u64, Vec<FontFeature>);

/// Plain paragraphs that were shaped, kept so that text that is measured, placed and drawn again (as
/// it is at every width of a window being resized) is shaped once and wrapped each time.
#[derive(Default)]
pub(crate) struct ShapeMemo {
    entries: std::sync::Mutex<std::collections::HashMap<MemoKey, std::sync::Arc<KeptParagraph>>>,
    /// The ellipsis of a font at a size, which every line that is cut asks for.
    ellipses: std::sync::Mutex<std::collections::HashMap<EllipsisKey, Ellipsis>>,
    /// How many glyphs the paragraphs hold, which is what the size of the memo is counted in.
    glyphs: std::sync::atomic::AtomicUsize,
}

/// An ellipsis: its glyphs and their width.
type Ellipsis = std::sync::Arc<(Vec<ShapedGlyph>, f32)>;

/// Borrowed lookup trait so `ShapeMemo` cache hits perform zero `String` or `Vec` allocations.
trait MemoLookup {
    fn parts(&self) -> (FontId, u32, u64, u32, TextDirection, &[FontFeature], &str);
}

impl PartialEq for dyn MemoLookup + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn MemoLookup + '_ {}

impl std::hash::Hash for dyn MemoLookup + '_ {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

/// What a paragraph's shaping depends on. A font that was registered, or whose data arrived, since
/// is a reason to shape again: they are told by the epoch, and by `forget`.
#[derive(PartialEq, Eq, Hash)]
struct MemoKey {
    font: FontId,
    size: u32,
    epoch: u64,
    tracking: u32,
    direction: TextDirection,
    features: Vec<FontFeature>,
    text: String,
}

struct MemoKeyRef<'a> {
    font: FontId,
    size: u32,
    epoch: u64,
    tracking: u32,
    direction: TextDirection,
    features: &'a [FontFeature],
    text: &'a str,
}

impl MemoLookup for MemoKey {
    fn parts(&self) -> (FontId, u32, u64, u32, TextDirection, &[FontFeature], &str) {
        (
            self.font,
            self.size,
            self.epoch,
            self.tracking,
            self.direction,
            &self.features,
            &self.text,
        )
    }
}

impl MemoLookup for MemoKeyRef<'_> {
    fn parts(&self) -> (FontId, u32, u64, u32, TextDirection, &[FontFeature], &str) {
        (
            self.font,
            self.size,
            self.epoch,
            self.tracking,
            self.direction,
            self.features,
            self.text,
        )
    }
}

impl<'a> std::borrow::Borrow<dyn MemoLookup + 'a> for MemoKey {
    fn borrow(&self) -> &(dyn MemoLookup + 'a) {
        self
    }
}

/// The shaping of a paragraph, which is the same at every width.
struct KeptParagraph {
    glyphs: Vec<ShapedGlyph>,
    breaks: Vec<BreakGlyph>,
    base_level: u8,
    levels: Vec<u8>,
    classes: Vec<BidiClass>,
}

/// Most glyphs the paragraphs of the memo hold, about 40 bytes each with their breaks: 40 MB. A window of
/// text-heavy views has some tens of thousands, and a memo that is too small for what is drawn is worse
/// than none, since it shapes again what it just dropped in every frame.
const MEMO_GLYPHS: usize = 1_000_000;

/// Cap on total cached paragraphs so empty/zero-glyph paragraphs cannot grow the map unboundedly.
const MAX_MEMO_ENTRIES: usize = 16_384;

impl ShapeMemo {
    /// How many paragraphs are kept.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.lock().map_or(0, |entries| entries.len())
    }

    /// Drops everything: the fonts that shape text changed.
    pub(crate) fn forget(&self) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.clear();
        }

        self.glyphs.store(0, std::sync::atomic::Ordering::Relaxed);

        if let Ok(mut ellipses) = self.ellipses.lock() {
            ellipses.clear();
        }
    }
}

/// Storage for a paragraph's shaped glyphs: shared `Arc<KeptParagraph>` on `ShapeMemo` hits (zero
/// cloning of glyphs/breaks/runs/placeholders), or owned vectors for styled/uncached paragraphs.
enum ParagraphData {
    Kept(std::sync::Arc<KeptParagraph>),
    Owned {
        glyphs: Vec<ShapedGlyph>,
        runs: Vec<u32>,
        placeholders: Vec<bool>,
        breaks: Vec<BreakGlyph>,
        base_level: u8,
        levels: Vec<u8>,
        classes: Vec<BidiClass>,
    },
}

impl ParagraphData {
    fn glyphs(&self) -> &[ShapedGlyph] {
        match self {
            Self::Kept(kept) => &kept.glyphs,
            Self::Owned { glyphs, .. } => glyphs,
        }
    }

    fn breaks(&self) -> &[BreakGlyph] {
        match self {
            Self::Kept(kept) => &kept.breaks,
            Self::Owned { breaks, .. } => breaks,
        }
    }

    fn base_level(&self) -> u8 {
        match self {
            Self::Kept(kept) => kept.base_level,
            Self::Owned { base_level, .. } => *base_level,
        }
    }

    fn levels(&self) -> &[u8] {
        match self {
            Self::Kept(kept) => &kept.levels,
            Self::Owned { levels, .. } => levels,
        }
    }

    fn classes(&self) -> &[BidiClass] {
        match self {
            Self::Kept(kept) => &kept.classes,
            Self::Owned { classes, .. } => classes,
        }
    }

    fn run_at(&self, index: usize) -> u32 {
        match self {
            Self::Kept(_) => 0,
            Self::Owned { runs, .. } => runs[index],
        }
    }

    fn placeholder_at(&self, index: usize) -> bool {
        match self {
            Self::Kept(_) => false,
            Self::Owned { placeholders, .. } => placeholders[index],
        }
    }
}

/// A paragraph, shaped and broken into lines, before the line limit is applied.
struct Paragraph {
    /// Byte offset of the paragraph in the text.
    start: usize,
    /// Byte offset one past its text, at the line break or the end.
    end: usize,
    data: ParagraphData,
    lines: Vec<LineRange>,
}

impl Paragraph {
    fn breaks(&self) -> &[BreakGlyph] {
        self.data.breaks()
    }

    /// The byte where a line ending before glyph `end` stops.
    fn byte_before(&self, end: usize) -> usize {
        match self.data.glyphs().get(end) {
            Some(glyph) => self.start + glyph.cluster,
            None => self.end,
        }
    }

    /// The glyphs `begin..end` placed along a line starting at `x = 0.0`.
    fn place(&self, begin: usize, end: usize) -> Vec<LaidGlyph> {
        self.place_shifted(begin, end, 0.0)
    }

    /// The glyphs `begin..end` placed along a line starting at `start_x`, adding inter-cluster
    /// tracking between visible glyphs without trailing tracking past the last visible glyph.
    /// For bidirectional paragraphs, clusters are visually reordered per UAX #9 L1/L2.
    fn place_shifted(&self, begin: usize, end: usize, start_x: f32) -> Vec<LaidGlyph> {
        let glyphs = self.data.glyphs();
        let breaks = self.data.breaks();
        let levels = self.data.levels();
        let last_visible = (begin..end).rev().find(|&index| !breaks[index].is_space);

        if levels.is_empty() {
            let mut x = start_x;
            let mut placed = Vec::with_capacity(end.saturating_sub(begin));

            for index in begin..end {
                let glyph = &glyphs[index];
                let extra = match last_visible {
                    Some(last) if index < last => breaks[index].tracking,
                    _ => 0.0,
                };
                let advance = glyph.advance + extra;

                placed.push(LaidGlyph {
                    font: glyph.font,
                    glyph: glyph.glyph,
                    cluster: self.start + glyph.cluster,
                    x,
                    x_offset: glyph.x_offset,
                    y_offset: glyph.y_offset,
                    advance,
                    is_space: breaks[index].is_space,
                    run: self.data.run_at(index),
                    placeholder: self.data.placeholder_at(index),
                    bidi_level: 0,
                });

                x += advance;
            }

            return placed;
        }

        // Group logical glyphs into atomic clusters so multi-glyph clusters (for example base +
        // diacritic) keep their intra-cluster visual order while clusters reorder per UAX #9 L1/L2.
        let classes = self.data.classes();
        let mut clusters: Vec<std::ops::Range<usize>> = Vec::new();
        let mut items: Vec<(BidiClass, u8)> = Vec::new();
        let mut i = begin;

        while i < end {
            let cluster = glyphs[i].cluster;
            let level = levels[i];
            let class = classes[i];
            let start = i;
            i += 1;
            while i < end && glyphs[i].cluster == cluster && levels[i] == level {
                i += 1;
            }
            clusters.push(start..i);
            items.push((class, level));
        }

        let ordered = reorder_line(&items, self.data.base_level());
        let mut x = start_x;
        let mut placed = Vec::with_capacity(end.saturating_sub(begin));

        for (cluster_idx, visual_level) in ordered {
            for index in clusters[cluster_idx].clone() {
                let glyph = &glyphs[index];
                let extra = match last_visible {
                    Some(last) if index < last => breaks[index].tracking,
                    _ => 0.0,
                };
                let advance = glyph.advance + extra;

                placed.push(LaidGlyph {
                    font: glyph.font,
                    glyph: glyph.glyph,
                    cluster: self.start + glyph.cluster,
                    x,
                    x_offset: glyph.x_offset,
                    y_offset: glyph.y_offset,
                    advance,
                    is_space: breaks[index].is_space,
                    run: self.data.run_at(index),
                    placeholder: self.data.placeholder_at(index),
                    bidi_level: visual_level,
                });

                x += advance;
            }
        }

        placed
    }
}

/// What a line may do after each glyph, from the character that glyph stands for, plus per-cluster
/// tracking on the last glyph of each non-placeholder cluster.
fn break_glyphs(
    text: &str,
    glyphs: &[ShapedGlyph],
    placeholders: &[bool],
    tracking: f32,
) -> Vec<BreakGlyph> {
    let mut breaks = Vec::with_capacity(glyphs.len());

    for glyph in glyphs {
        let character = text
            .get(glyph.cluster..)
            .and_then(|rest| rest.chars().next());

        let is_space = matches!(character, Some(' ' | '\t'));
        let is_hyphen = character == Some('-');
        let is_cjk = character.is_some_and(breaks_anywhere);

        breaks.push(BreakGlyph {
            advance: glyph.advance,
            tracking: 0.0,
            is_space,
            break_after: is_space || is_hyphen || is_cjk,
        });
    }

    if tracking != 0.0 {
        let mut i = 0;

        while i < glyphs.len() {
            let cluster = glyphs[i].cluster;
            let mut cluster_advance = 0.0_f32;
            let mut has_placeholder = false;

            while i < glyphs.len() && glyphs[i].cluster == cluster {
                cluster_advance += glyphs[i].advance;
                if placeholders.get(i).copied().unwrap_or(false) {
                    has_placeholder = true;
                }
                i += 1;
            }

            if !has_placeholder {
                let extra = if tracking < 0.0 {
                    tracking.max(-cluster_advance.max(0.0))
                } else {
                    tracking
                };
                breaks[i - 1].tracking = extra;
            }
        }
    }

    breaks
}

impl FontLibrary {
    /// Lays out `text`. Returns `None` for an unknown font.
    ///
    /// Paragraphs end at line breaks; each wraps at the maximum width. When there are more lines
    /// than the line limit or the height allows, the extra lines are dropped and the last one is
    /// shortened to make room for an ellipsis.
    pub fn layout(&self, text: &str, options: &LayoutOptions) -> Option<TextLayout> {
        self.layout_runs(text, &[], options)
    }

    /// Like [`layout`](Self::layout), but does not read from or insert into the shared shaping
    /// memo. Use for transient text (such as frame-time readouts) whose strings change every
    /// refresh and would otherwise accumulate in the memo.
    pub fn layout_uncached(&self, text: &str, options: &LayoutOptions) -> Option<TextLayout> {
        self.layout_runs_with(text, &[], options, false)
    }

    /// [`layout`](Self::layout) with stretches of the text in fonts of their own: the text outside
    /// every run is in `options.font`. The lines are as high as the tallest font in use, as the
    /// fonts that stand in for missing glyphs are not counted. Runs that are not inside the text, or
    /// overlap, are left out; the glyphs say which run they are in.
    pub fn layout_runs(
        &self,
        text: &str,
        runs: &[StyledRun],
        options: &LayoutOptions,
    ) -> Option<TextLayout> {
        self.layout_runs_with(text, runs, options, true)
    }

    fn layout_runs_with(
        &self,
        text: &str,
        runs: &[StyledRun],
        options: &LayoutOptions,
        cache: bool,
    ) -> Option<TextLayout> {
        elg_core::elg_zone!("text layout");

        let metrics = self.metrics(options.font)?;
        let size = sane_size(options.size);
        let tracking = sane_tracking(options.tracking);
        let runs = self.usable(styled::clean(text, runs), options.font);
        let mut natural_ascent = metrics.ascent * size;
        let mut natural_line_height = metrics.line_height(size);

        for run in &runs {
            if let Some(own) = self.metrics(run.font) {
                natural_ascent = natural_ascent.max(own.ascent * size);
                natural_line_height = natural_line_height.max(own.line_height(size));
            }
        }

        let (ascent, line_height, line_spacing) =
            effective_line_metrics(natural_ascent, natural_line_height, options);

        let max_width = match options.max_width {
            Some(width) if !width.is_nan() => width.max(0.0),
            _ => f32::INFINITY,
        };

        let paragraphs = self.paragraphs(
            text,
            &runs,
            ShapeParams {
                font: options.font,
                size,
                tracking,
                direction: options.direction,
                features: &options.features,
                cache,
            },
            max_width,
        )?;
        let rtl = paragraphs
            .first()
            .is_some_and(|paragraph| paragraph.data.base_level() % 2 == 1);
        let max_lines = allowed_lines(options, line_height, line_spacing);
        let total: usize = paragraphs.iter().map(|p| p.lines.len()).sum();

        let lines = if total > max_lines {
            let (ellipsis, ellipsis_width) = self.ellipsis(options.font, size, &options.features);

            truncate_lines(
                &paragraphs,
                total,
                max_lines,
                options.truncation_mode,
                &ellipsis,
                ellipsis_width,
                max_width,
            )
        } else {
            keep_lines(&paragraphs, max_lines)
        };

        let stops = caret_stops(&lines, text);

        Some(TextLayout {
            lines,
            stops,
            ascent,
            font_ascent: natural_ascent,
            line_height,
            line_spacing,
            text_len: text.len(),
            rtl,
        })
    }

    /// The runs whose fonts exist; the others are shaped in the text's own font.
    fn usable(&self, mut runs: Vec<CleanRun>, base: FontId) -> Vec<CleanRun> {
        for run in &mut runs {
            if self.metrics(run.font).is_none() {
                run.font = base;
            }
        }

        runs
    }

    /// The glyphs, the run and placeholder mark of each, and the break opportunities of the paragraph
    /// `body`, which begins at byte `start` of `text`. Plain text (no runs) is shaped once.
    fn shaped_paragraph(
        &self,
        text: &str,
        body: &str,
        start: usize,
        runs: &[CleanRun],
        params: ShapeParams<'_>,
    ) -> Option<ParagraphData> {
        let ShapeParams {
            font,
            size,
            tracking,
            direction,
            features,
            cache,
        } = params;
        let size_bits = size.to_bits();
        let tracking_bits = tracking.to_bits();
        let epoch = self.epoch();
        if cache && runs.is_empty() {
            let lookup = MemoKeyRef {
                font,
                size: size_bits,
                epoch,
                tracking: tracking_bits,
                direction,
                features,
                text: body,
            };
            if let Ok(entries) = self.shaping.entries.lock()
                && let Some(kept) = entries.get(&lookup as &dyn MemoLookup)
            {
                return Some(ParagraphData::Kept(std::sync::Arc::clone(kept)));
            }
        }

        elg_core::elg_zone!("text shaping (not kept)");

        let bidi = BidiParagraph::analyze(body, direction);
        let base_level = bidi.base_level;
        let Shaped {
            glyphs,
            runs: glyph_runs,
            placeholders,
            levels,
            classes,
            pieces,
        } = self.shape_paragraph(
            text,
            start..start + body.len(),
            runs,
            font,
            size,
            features,
            &bidi,
        )?;
        let mut breaks = break_glyphs(body, &glyphs, &placeholders, tracking);

        styled::mark_breaks(&mut breaks, &pieces);

        if cache
            && runs.is_empty()
            && glyph_runs.iter().all(|run| *run == 0)
            && placeholders.iter().all(|placeholder| !placeholder)
        {
            let kept = std::sync::Arc::new(KeptParagraph {
                glyphs,
                breaks,
                base_level,
                levels,
                classes,
            });
            let weight = kept.glyphs.len().max(1);

            if let Ok(mut entries) = self.shaping.entries.lock() {
                let held = self
                    .shaping
                    .glyphs
                    .fetch_add(weight, std::sync::atomic::Ordering::Relaxed)
                    + weight;

                if held > MEMO_GLYPHS || entries.len() >= MAX_MEMO_ENTRIES {
                    // Drop half of entries; if remaining glyphs still exceed budget, clear so
                    // subsequent inserts do not re-trigger O(N) retain on every call.
                    let mut count = 0;
                    let half = entries.len() / 2;

                    entries.retain(|_, _| {
                        count += 1;

                        count <= half
                    });

                    let mut left: usize = entries
                        .values()
                        .map(|entry| entry.glyphs.len().max(1))
                        .sum();
                    if left + weight > MEMO_GLYPHS {
                        entries.clear();
                        left = 0;
                    }

                    self.shaping
                        .glyphs
                        .store(left + weight, std::sync::atomic::Ordering::Relaxed);
                }

                let key = MemoKey {
                    font,
                    size: size_bits,
                    epoch,
                    tracking: tracking_bits,
                    direction,
                    features: features.to_vec(),
                    text: body.to_owned(),
                };
                entries.insert(key, std::sync::Arc::clone(&kept));
            }

            return Some(ParagraphData::Kept(kept));
        }

        Some(ParagraphData::Owned {
            glyphs,
            runs: glyph_runs,
            placeholders,
            breaks,
            base_level,
            levels,
            classes,
        })
    }

    /// Splits `text` at line breaks, shapes each paragraph and breaks it into lines.
    fn paragraphs(
        &self,
        text: &str,
        runs: &[CleanRun],
        params: ShapeParams<'_>,
        max_width: f32,
    ) -> Option<Vec<Paragraph>> {
        let mut paragraphs = Vec::new();
        let mut start = 0;

        for piece in text.split('\n') {
            let after_piece = start + piece.len();
            let body = piece.strip_suffix('\r').unwrap_or(piece);

            let data = self.shaped_paragraph(text, body, start, runs, params)?;
            let lines = wrap(data.breaks(), max_width);

            paragraphs.push(Paragraph {
                start,
                // Before a carriage return: that is where the line's text ends.
                end: start + body.len(),
                data,
                lines,
            });

            start = after_piece + 1;
        }

        Some(paragraphs)
    }

    /// The ellipsis in `font`: "…", or three periods when the font has no glyph for it.
    fn ellipsis(
        &self,
        font: FontId,
        size: f32,
        features: &[FontFeature],
    ) -> (Vec<ShapedGlyph>, f32) {
        // Shaping it builds the font's shaping tables, which a text cut at the end of a line did for every
        // layout of it: it is kept for the font and the size, until what shapes changes.
        let key = (font.0, size.to_bits(), self.epoch(), features.to_vec());

        if let Ok(kept) = self.shaping.ellipses.lock()
            && let Some(found) = kept.get(&key)
        {
            return (found.0.clone(), found.1);
        }

        let made = self.shape_ellipsis(font, size, features);

        if let Ok(mut kept) = self.shaping.ellipses.lock() {
            if kept.len() >= 256 {
                kept.clear();
            }

            kept.insert(key, std::sync::Arc::new(made.clone()));
        }

        made
    }

    fn shape_ellipsis(
        &self,
        font: FontId,
        size: f32,
        features: &[FontFeature],
    ) -> (Vec<ShapedGlyph>, f32) {
        let drawable = |text: &str| {
            let run = self.shape_with_features(font, text, size, features)?;

            let all_present = !run.glyphs.is_empty() && run.glyphs.iter().all(|g| g.glyph != 0);

            all_present.then_some(run.glyphs)
        };

        let glyphs = drawable("\u{2026}")
            .or_else(|| drawable("..."))
            .unwrap_or_default();

        let width = glyphs.iter().map(|g| g.advance).sum();

        (glyphs, width)
    }
}

/// Upper bound on explicit line heights, line spacing, and tracking in points.
const MAX_LINE_METRIC: f32 = 4.0e6;

/// A size that is a finite, non-negative, bounded number of points.
fn sane_size(size: f32) -> f32 {
    crate::font::sane_size(size)
}

fn sane_tracking(tracking: f32) -> f32 {
    if tracking.is_finite() {
        let clamped = tracking.clamp(-MAX_LINE_METRIC, MAX_LINE_METRIC);
        if clamped == 0.0 { 0.0 } else { clamped }
    } else {
        0.0
    }
}

fn sane_line_spacing(spacing: f32) -> f32 {
    if spacing.is_finite() {
        spacing.clamp(0.0, MAX_LINE_METRIC)
    } else {
        0.0
    }
}

/// Computes effective `(ascent, line_height, line_spacing)` with symmetric half-leading when an
/// explicit line height or multiplier is set.
fn effective_line_metrics(
    natural_ascent: f32,
    natural_line_height: f32,
    options: &LayoutOptions,
) -> (f32, f32, f32) {
    let line_height = if let Some(explicit) = options.line_height
        && explicit.is_finite()
        && explicit >= 0.0
    {
        explicit.min(MAX_LINE_METRIC)
    } else if let Some(multiple) = options.line_height_multiple
        && multiple.is_finite()
        && multiple > 0.0
    {
        (natural_line_height * multiple).min(MAX_LINE_METRIC)
    } else {
        natural_line_height
    };

    let leading = (line_height - natural_line_height) * 0.5;
    let ascent = natural_ascent + leading;
    let line_spacing = sane_line_spacing(options.line_spacing);

    (ascent, line_height, line_spacing)
}

/// How many lines may show: the line limit, and as many as the height has room for (at least one).
fn allowed_lines(options: &LayoutOptions, line_height: f32, line_spacing: f32) -> usize {
    let mut allowed = options
        .line_limit
        .filter(|&limit| limit > 0)
        .unwrap_or(usize::MAX);

    let height = options.max_height.filter(|h| h.is_finite());
    let step = line_height + line_spacing;

    if let Some(height) = height
        && step > 0.0
    {
        let fitting = ((height + line_spacing + 0.01) / step).floor().max(1.0);

        allowed = allowed.min(fitting as usize);
    }

    allowed
}

/// The first `max_lines` lines of the paragraphs, as they wrapped.
fn keep_lines(paragraphs: &[Paragraph], max_lines: usize) -> Vec<Line> {
    let mut lines = Vec::new();

    for paragraph in paragraphs {
        for range in &paragraph.lines {
            if lines.len() == max_lines {
                return lines;
            }

            lines.push(Line {
                glyphs: paragraph.place(range.begin, range.end),
                width: range.width,
                ellipsis: Vec::new(),
                end_byte: paragraph.byte_before(range.end),
            });
        }
    }

    lines
}

/// Builds a `Line` from the `index`th wrapped line across all paragraphs.
fn line_at_index(paragraphs: &[Paragraph], index: usize) -> Option<Line> {
    let (paragraph, range) = nth_line(paragraphs, index)?;

    Some(Line {
        glyphs: paragraph.place(range.begin, range.end),
        width: range.width,
        ellipsis: Vec::new(),
        end_byte: paragraph.byte_before(range.end),
    })
}

/// First glyph index of the cluster containing `index` within `begin..`.
fn cluster_start(glyphs: &[ShapedGlyph], begin: usize, mut index: usize) -> usize {
    let cluster = glyphs[index].cluster;

    while index > begin && glyphs[index - 1].cluster == cluster {
        index -= 1;
    }

    index
}

/// One past the last glyph index of the cluster containing `index` within `..end`.
fn cluster_end(glyphs: &[ShapedGlyph], end: usize, index: usize) -> usize {
    let cluster = glyphs[index].cluster;
    let mut next = index + 1;

    while next < end && glyphs[next].cluster == cluster {
        next += 1;
    }

    next
}

/// Truncates `paragraphs` to `max_lines` using `mode`.
fn truncate_lines(
    paragraphs: &[Paragraph],
    total: usize,
    max_lines: usize,
    mode: TruncationMode,
    ellipsis: &[ShapedGlyph],
    ellipsis_width: f32,
    max_width: f32,
) -> Vec<Line> {
    match mode {
        TruncationMode::Tail => {
            let mut lines = keep_lines(paragraphs, max_lines);
            cut_last_line(
                &mut lines,
                paragraphs,
                max_lines,
                ellipsis,
                ellipsis_width,
                max_width,
            );
            lines
        }
        TruncationMode::Head => cut_head_lines(
            paragraphs,
            total,
            max_lines,
            ellipsis,
            ellipsis_width,
            max_width,
        ),
        TruncationMode::Middle => cut_middle_lines(
            paragraphs,
            total,
            max_lines,
            ellipsis,
            ellipsis_width,
            max_width,
        ),
    }
}

/// Shortens the last kept line so an ellipsis fits after it, and draws the ellipsis there.
fn cut_last_line(
    lines: &mut [Line],
    paragraphs: &[Paragraph],
    max_lines: usize,
    ellipsis: &[ShapedGlyph],
    ellipsis_width: f32,
    max_width: f32,
) {
    let Some((paragraph, range)) = nth_line(paragraphs, max_lines - 1) else {
        return;
    };

    let breaks = paragraph.breaks();
    let glyphs = paragraph.data.glyphs();

    let trim_spaces = |end: &mut usize| {
        while *end > range.begin && breaks[*end - 1].is_space {
            *end -= 1;
        }
    };

    let mut end = range.end;
    trim_spaces(&mut end);

    // Take clusters off until the visible text and the ellipsis fit the width.
    while end > range.begin
        && trimmed_width(breaks, range.begin, end) + ellipsis_width > max_width + FIT_TOLERANCE
    {
        end = cluster_start(glyphs, range.begin, end - 1);
        trim_spaces(&mut end);
    }

    let visible = trimmed_width(breaks, range.begin, end);
    let end_byte = paragraph.byte_before(end);

    let Some(line) = lines.last_mut() else {
        return;
    };

    line.glyphs = paragraph.place(range.begin, end);
    line.width = visible + ellipsis_width;
    line.end_byte = end_byte;
    line.ellipsis = place_ellipsis(ellipsis, visible, end_byte);
}

/// Keeps the trailing `max_lines` lines with a leading ellipsis on the first kept line.
fn cut_head_lines(
    paragraphs: &[Paragraph],
    total: usize,
    max_lines: usize,
    ellipsis: &[ShapedGlyph],
    ellipsis_width: f32,
    max_width: f32,
) -> Vec<Line> {
    if max_lines == 1 {
        let Some(paragraph) = paragraphs.last() else {
            return Vec::new();
        };
        let breaks = paragraph.breaks();
        let glyphs = paragraph.data.glyphs();
        let end = glyphs.len();
        let budget = (max_width - ellipsis_width).max(0.0);
        let mut start = end;

        while start > 0 {
            let candidate = cluster_start(glyphs, 0, start - 1);
            if trimmed_width(breaks, candidate, end) <= budget + FIT_TOLERANCE {
                start = candidate;
            } else {
                break;
            }
        }

        if start > 0 {
            let trimmed = (start..end).find(|&i| !breaks[i].is_space).unwrap_or(start);
            start = trimmed;
        }

        let visible = trimmed_width(breaks, start, end);
        let cut_byte = paragraph.byte_before(start);

        return vec![Line {
            glyphs: paragraph.place_shifted(start, end, ellipsis_width),
            width: ellipsis_width + visible,
            ellipsis: place_ellipsis(ellipsis, 0.0, cut_byte),
            end_byte: paragraph.end,
        }];
    }

    let first_kept = total.saturating_sub(max_lines);
    let mut lines: Vec<Line> = (first_kept..total)
        .filter_map(|index| line_at_index(paragraphs, index))
        .collect();

    let Some((paragraph, range)) = nth_line(paragraphs, first_kept) else {
        return lines;
    };
    let breaks = paragraph.breaks();
    let glyphs = paragraph.data.glyphs();
    let mut start = range.begin;
    let end = range.end;

    while start < end
        && ellipsis_width + trimmed_width(breaks, start, end) > max_width + FIT_TOLERANCE
    {
        start = cluster_end(glyphs, end, start);
        while start < end && breaks[start].is_space {
            start += 1;
        }
    }

    let visible = trimmed_width(breaks, start, end);
    let cut_byte = paragraph.byte_before(start);

    if let Some(first) = lines.first_mut() {
        first.glyphs = paragraph.place_shifted(start, end, ellipsis_width);
        first.width = ellipsis_width + visible;
        first.ellipsis = place_ellipsis(ellipsis, 0.0, cut_byte);
        first.end_byte = paragraph.byte_before(end);
    }

    lines
}

/// Keeps the start and end of the text with an ellipsis placed in the middle.
fn cut_middle_lines(
    paragraphs: &[Paragraph],
    total: usize,
    max_lines: usize,
    ellipsis: &[ShapedGlyph],
    ellipsis_width: f32,
    max_width: f32,
) -> Vec<Line> {
    let head_lines = max_lines / 2;
    let tail_lines = max_lines - 1 - head_lines;

    let (p_para, p_begin, p_limit) = if max_lines == 1 {
        let Some(first) = paragraphs.first() else {
            return Vec::new();
        };
        (first, 0, first.data.glyphs().len())
    } else {
        let Some((para, range)) = nth_line(paragraphs, head_lines) else {
            return keep_lines(paragraphs, max_lines);
        };
        (para, range.begin, range.end)
    };

    let (s_para, s_begin, s_end) = if tail_lines == 0 {
        let Some(last) = paragraphs.last() else {
            return Vec::new();
        };
        let floor = if std::ptr::eq(p_para, last) {
            p_begin
        } else {
            0
        };
        (last, floor, last.data.glyphs().len())
    } else {
        let Some((para, range)) = nth_line(paragraphs, total - 1 - tail_lines) else {
            return keep_lines(paragraphs, max_lines);
        };
        (para, range.begin, range.end)
    };

    let same_para = std::ptr::eq(p_para, s_para);
    let p_breaks = p_para.breaks();
    let p_glyphs = p_para.data.glyphs();
    let s_breaks = s_para.breaks();
    let s_glyphs = s_para.data.glyphs();

    let budget = (max_width - ellipsis_width).max(0.0);
    let half = budget * 0.5;

    let mut p_end = p_begin;
    while p_end < p_limit {
        let next = cluster_end(p_glyphs, p_limit, p_end);
        if trimmed_width(p_breaks, p_begin, next) <= half + FIT_TOLERANCE {
            p_end = next;
        } else {
            break;
        }
    }
    while p_end > p_begin && p_breaks[p_end - 1].is_space {
        p_end -= 1;
    }
    let mut p_width = trimmed_width(p_breaks, p_begin, p_end);

    let s_floor = if same_para {
        s_begin.max(p_end)
    } else {
        s_begin
    };
    let mut s_start = s_end;
    while s_start > s_floor {
        let prev = cluster_start(s_glyphs, s_floor, s_start - 1);
        if trimmed_width(s_breaks, prev, s_end) <= (budget - p_width).max(0.0) + FIT_TOLERANCE {
            s_start = prev;
        } else {
            break;
        }
    }
    if s_start > s_floor {
        let trimmed = (s_start..s_end)
            .find(|&i| !s_breaks[i].is_space)
            .unwrap_or(s_start);
        s_start = trimmed;
    }
    let s_width = trimmed_width(s_breaks, s_start, s_end);

    // If the suffix used less than half the budget, let the prefix take the remaining room.
    let p_cap = if same_para {
        p_limit.min(s_start)
    } else {
        p_limit
    };
    while p_end < p_cap {
        let next = cluster_end(p_glyphs, p_cap, p_end);
        if trimmed_width(p_breaks, p_begin, next) + s_width <= budget + FIT_TOLERANCE {
            p_end = next;
        } else {
            break;
        }
    }
    while p_end > p_begin && p_breaks[p_end - 1].is_space {
        p_end -= 1;
    }
    p_width = trimmed_width(p_breaks, p_begin, p_end);

    let cut_byte = p_para.byte_before(p_end);
    let mut combined = p_para.place_shifted(p_begin, p_end, 0.0);
    let suffix = s_para.place_shifted(s_start, s_end, p_width + ellipsis_width);
    combined.extend(suffix);

    let middle = Line {
        glyphs: combined,
        width: p_width + ellipsis_width + s_width,
        ellipsis: place_ellipsis(ellipsis, p_width, cut_byte),
        end_byte: s_para.byte_before(s_end),
    };

    let mut lines = Vec::with_capacity(max_lines);
    for index in 0..head_lines {
        if let Some(line) = line_at_index(paragraphs, index) {
            lines.push(line);
        }
    }
    lines.push(middle);
    for index in (total - tail_lines)..total {
        if let Some(line) = line_at_index(paragraphs, index) {
            lines.push(line);
        }
    }

    lines
}

/// The paragraph and line range of the `index`th line of all the paragraphs.
fn nth_line(paragraphs: &[Paragraph], index: usize) -> Option<(&Paragraph, LineRange)> {
    let mut remaining = index;

    for paragraph in paragraphs {
        if remaining < paragraph.lines.len() {
            return Some((paragraph, paragraph.lines[remaining]));
        }

        remaining -= paragraph.lines.len();
    }

    None
}

/// The ellipsis glyphs laid after `start_x`, standing for the text from `end_byte` on.
fn place_ellipsis(ellipsis: &[ShapedGlyph], start_x: f32, end_byte: usize) -> Vec<LaidGlyph> {
    let mut x = start_x;
    let mut placed = Vec::new();

    for glyph in ellipsis {
        placed.push(LaidGlyph {
            font: glyph.font,
            glyph: glyph.glyph,
            cluster: end_byte,
            x,
            x_offset: glyph.x_offset,
            y_offset: glyph.y_offset,
            advance: glyph.advance,
            is_space: false,
            run: 0,
            placeholder: false,
            bidi_level: 0,
        });

        x += glyph.advance;
    }

    placed
}

/// Characters that extend the preceding grapheme cluster (combining marks, joiners, variation
/// selectors, emoji skin tone modifiers) and should not receive internal ligature caret stops.
fn is_extending_cluster_char(c: char) -> bool {
    matches!(
        c as u32,
        0x0300..=0x036F
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x064B..=0x065F
            | 0x0670
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200C..=0x200D
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xE0100..=0xE01EF
            | 0x1F3FB..=0x1F3FF
    )
}

/// Byte offsets of distinct base characters inside `text[start..end]`, used to subdivide
/// multi-character OpenType ligatures (like `"fi"`) into proportional caret stops while keeping
/// combining marks and ZWJ sequences attached to their base.
fn cluster_sub_stops(text: &str, start: usize, end: usize) -> Vec<usize> {
    let Some(slice) = text.get(start..end) else {
        return vec![start];
    };

    let mut offsets = Vec::new();
    let mut after_zwj = false;

    for (rel, c) in slice.char_indices() {
        if rel == 0 {
            offsets.push(start);
        } else if !after_zwj && !is_extending_cluster_char(c) {
            offsets.push(start + rel);
        }
        after_zwj = c == '\u{200D}';
    }

    if offsets.is_empty() {
        offsets.push(start);
    }

    offsets
}

/// One stop per cluster start (subdividing multi-character ligatures proportionally), and one at
/// the end of every line, ordered by logical byte offset within each line (handling LTR, RTL,
/// and mixed bidirectional runs).
fn caret_stops(lines: &[Line], text: &str) -> Vec<CaretStop> {
    let text_len = text.len();
    let mut stops = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        let has_rtl = line.glyphs.iter().any(|g| g.bidi_level % 2 == 1);
        let line_start = stops.len();
        let line_end = line.end_byte.min(text_len);
        let ellipsis_span = line.ellipsis.first().map(|first| {
            let end_x = line
                .ellipsis
                .last()
                .map_or(first.x, |last| last.x + last.advance);
            (first.x, end_x, first.cluster)
        });

        if has_rtl {
            // Collect visual clusters with their (cluster_byte, x_left, x_right, is_rtl).
            let mut clusters: Vec<(usize, f32, f32, bool)> = Vec::new();
            let mut i = 0;
            while i < line.glyphs.len() {
                let cluster = line.glyphs[i].cluster;
                let rtl = line.glyphs[i].bidi_level % 2 == 1;
                let x_left = line.glyphs[i].x;
                let mut x_right = x_left;
                while i < line.glyphs.len()
                    && line.glyphs[i].cluster == cluster
                    && (line.glyphs[i].bidi_level % 2 == 1) == rtl
                {
                    x_right += line.glyphs[i].advance;
                    i += 1;
                }
                clusters.push((cluster, x_left, x_right, rtl));
            }

            // Sort by logical byte offset to find each cluster's byte span cleanly.
            clusters.sort_by_key(|&(byte, ..)| byte);

            for (pos, &(cluster, x_left, x_right, rtl)) in clusters.iter().enumerate() {
                let next_byte = clusters
                    .get(pos + 1)
                    .map_or(line_end, |&(next, ..)| next.min(line_end));
                let advance = x_right - x_left;
                let sub = if next_byte > cluster {
                    cluster_sub_stops(text, cluster, next_byte)
                } else {
                    vec![cluster]
                };
                let count = sub.len() as f32;
                for (part, byte) in sub.into_iter().enumerate() {
                    let frac = part as f32 / count;
                    let x = if rtl {
                        x_right - advance * frac
                    } else {
                        x_left + advance * frac
                    };
                    stops.push(CaretStop {
                        byte,
                        x,
                        line: index,
                    });
                }
            }

            // Trailing stop at `line_end`: trailing edge of the logically last cluster on the line.
            let end_x = clusters.last().map_or(
                0.0,
                |&(_, x_left, x_right, rtl)| {
                    if rtl { x_left } else { x_right }
                },
            );
            stops.push(CaretStop {
                byte: line_end,
                x: end_x,
                line: index,
            });

            stops[line_start..].sort_by_key(|stop| stop.byte);
            let mut write = line_start;
            for read in line_start..stops.len() {
                if write > line_start && stops[write - 1].byte == stops[read].byte {
                    stops[write - 1] = stops[read];
                } else {
                    stops[write] = stops[read];
                    write += 1;
                }
            }
            stops.truncate(write);
        } else {
            let mut x = line.glyphs.first().map_or(0.0, |g| g.x);
            let mut i = 0;
            while i < line.glyphs.len() {
                let cluster = line.glyphs[i].cluster;
                let x_start = line.glyphs[i].x;
                x = x_start;
                while i < line.glyphs.len() && line.glyphs[i].cluster == cluster {
                    x += line.glyphs[i].advance;
                    i += 1;
                }
                let crossed_ellipsis = ellipsis_span.filter(|&(ex, end_x, _)| {
                    line.glyphs
                        .get(i)
                        .is_some_and(|next| x <= ex + 1e-3 && next.x >= end_x - 1e-3)
                });
                let next_cluster = if let Some((_, _, cut_byte)) = crossed_ellipsis {
                    cut_byte.min(line_end)
                } else {
                    line.glyphs
                        .get(i)
                        .map_or(line_end, |g| g.cluster.min(line_end))
                };
                let advance = x - x_start;
                let sub = if next_cluster > cluster {
                    cluster_sub_stops(text, cluster, next_cluster)
                } else {
                    vec![cluster]
                };
                let count = sub.len() as f32;
                for (part, byte) in sub.into_iter().enumerate() {
                    stops.push(CaretStop {
                        byte,
                        x: x_start + advance * (part as f32 / count),
                        line: index,
                    });
                }
                if let Some((_, _, cut_byte)) = crossed_ellipsis {
                    let cut_byte = cut_byte.min(line_end);
                    let repeats = stops
                        .last()
                        .is_some_and(|last| last.line == index && last.byte == cut_byte);
                    if !repeats {
                        stops.push(CaretStop {
                            byte: cut_byte,
                            x,
                            line: index,
                        });
                    }
                }
            }

            let end = CaretStop {
                byte: line_end,
                x,
                line: index,
            };

            let repeats_last = stops
                .last()
                .is_some_and(|last| last.line == index && last.byte == end.byte);

            if !repeats_last {
                stops.push(end);
            }
        }
    }

    if stops.is_empty() {
        stops.push(CaretStop {
            byte: 0,
            x: 0.0,
            line: 0,
        });
    }

    stops
}

impl TextLayout {
    /// The lines, top to bottom. There is always at least one.
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The distance from the top of a line to its baseline (including half-leading when an
    /// explicit line height is set).
    pub fn ascent(&self) -> f32 {
        self.ascent
    }

    /// The font's natural ascent above the baseline in points (without explicit line-height
    /// half-leading), used for glyph-relative decorations such as strikethrough.
    pub fn font_ascent(&self) -> f32 {
        self.font_ascent
    }

    /// The height of one line box.
    pub fn line_height(&self) -> f32 {
        self.line_height
    }

    /// Extra vertical space between consecutive lines.
    pub fn line_spacing(&self) -> f32 {
        self.line_spacing
    }

    /// The vertical distance between two consecutive baselines (`line_height + line_spacing`).
    pub fn line_step(&self) -> f32 {
        self.line_height + self.line_spacing
    }

    /// The top y-coordinate of line `index`, relative to the frame's top.
    pub fn line_top(&self, index: usize) -> f32 {
        index as f32 * self.line_step()
    }

    /// The distance from the top of the frame to the first line's baseline.
    pub fn first_baseline(&self) -> f32 {
        self.ascent
    }

    /// The distance from the top of the frame to the last line's baseline.
    pub fn last_baseline(&self) -> f32 {
        self.ascent + self.lines.len().saturating_sub(1) as f32 * self.line_step()
    }

    /// The caret stops, in text order.
    pub fn caret_stops(&self) -> &[CaretStop] {
        &self.stops
    }

    /// The width of the widest line.
    pub fn width(&self) -> f32 {
        self.lines.iter().map(|line| line.width).fold(0.0, f32::max)
    }

    /// The height of all lines, including `line_spacing` between consecutive lines.
    pub fn height(&self) -> f32 {
        if self.lines.is_empty() {
            0.0
        } else {
            self.lines.len() as f32 * self.line_height
                + (self.lines.len() - 1) as f32 * self.line_spacing
        }
    }

    /// The size the text takes.
    pub fn size(&self) -> Size {
        Size::new(self.width(), self.height())
    }

    /// The length of the text this layout is of.
    pub fn text_len(&self) -> usize {
        self.text_len
    }

    /// Whether the first paragraph's resolved base direction is right-to-left.
    pub fn is_rtl(&self) -> bool {
        self.rtl
    }

    /// How far line `index` is moved right by `alignment` in a frame `frame_width` wide.
    pub fn line_offset(&self, index: usize, frame_width: f32, alignment: TextAlignment) -> f32 {
        let width = self.lines.get(index).map_or(0.0, |line| line.width);

        (frame_width - width) * alignment.fraction()
    }

    /// The baseline of line `index` for a frame whose top is at `frame_y`, snapped to whole device
    /// pixels at `scale` pixels per point.
    pub fn baseline(&self, index: usize, frame_y: f32, scale: f32) -> f32 {
        let y = frame_y + self.ascent + index as f32 * self.line_step();

        if scale > 0.0 && scale.is_finite() {
            (y * scale).round() / scale
        } else {
            y
        }
    }

    /// The glyph under `point`, given relative to the frame's top-left. Unlike
    /// [`offset_at`](Self::offset_at) it never clamps: a point below the text, in the spacing gap
    /// between lines, or beside the line, or not a number, is on no glyph.
    pub fn glyph_at(
        &self,
        point: Point,
        frame_width: f32,
        alignment: TextAlignment,
    ) -> Option<&LaidGlyph> {
        let step = self.line_step();
        let inside = point.x.is_finite() && point.y.is_finite() && point.y >= 0.0;

        if !inside || step <= 0.0 || self.line_height <= 0.0 {
            return None;
        }

        let index = (point.y / step).floor() as usize;
        let local_y = point.y - index as f32 * step;
        if local_y >= self.line_height {
            return None;
        }

        let line = self.lines.get(index)?;
        let x = point.x - self.line_offset(index, frame_width, alignment);

        line.glyphs
            .iter()
            .find(|glyph| x >= glyph.x && x < glyph.x + glyph.advance)
    }

    /// The byte offset of the caret stop nearest `point`, given relative to the frame's top-left.
    ///
    /// The line comes from the height alone, clamped to the first and last line; on it the stop
    /// nearest in x wins, the earlier on a tie.
    pub fn offset_at(&self, point: Point, frame_width: f32, alignment: TextAlignment) -> usize {
        if point.x.is_nan() {
            return 0;
        }

        let line = self.line_at(point.y);
        let on_line = self.stops.iter().filter(|stop| stop.line == line);

        if point.x.is_infinite() {
            let extreme = if point.x.is_sign_negative() {
                on_line.min_by(|a, b| a.x.total_cmp(&b.x))
            } else {
                on_line.max_by(|a, b| a.x.total_cmp(&b.x))
            };
            return extreme.map_or(0, |stop| stop.byte);
        }

        let x = point.x - self.line_offset(line, frame_width, alignment);

        let mut nearest: Option<(usize, f32)> = None;

        for stop in on_line {
            let distance = (stop.x - x).abs();

            let closer = nearest.is_none_or(|(_, best)| distance < best);

            if closer {
                nearest = Some((stop.byte, distance));
            }
        }

        nearest.map_or(0, |(byte, _)| byte)
    }

    /// The line a height `y` below the frame's top falls on, clamped to the lines there are.
    fn line_at(&self, y: f32) -> usize {
        let step = self.line_step();
        let height = if step > 0.0 { step } else { 1.0 };
        let last = self.lines.len().saturating_sub(1);

        if y.is_nan() {
            return 0;
        }

        let line = ((y + self.line_spacing * 0.5) / height).floor().max(0.0) as usize;

        line.min(last)
    }

    /// The nearest caret stop's byte at or after `byte` (when `up`), else at or before it. Bytes
    /// past the last stop clamp to the last stop, so text cut off by a line limit cannot be reached.
    pub fn snapped(&self, byte: usize, up: bool) -> usize {
        let stop = if up {
            self.stops
                .iter()
                .find(|stop| stop.byte >= byte)
                .or(self.stops.last())
        } else {
            self.stops
                .iter()
                .rev()
                .find(|stop| stop.byte <= byte)
                .or(self.stops.first())
        };

        stop.map_or(0, |stop| stop.byte)
    }

    /// One rectangle per line for the selection `start..end` (bytes), relative to the frame's
    /// top-left. A selection that takes in a line break extends its line's rectangle a little.
    pub fn selection_rects(
        &self,
        start: usize,
        end: usize,
        text: &str,
        frame_width: f32,
        alignment: TextAlignment,
        size: f32,
    ) -> Vec<Rect> {
        let mut rects = Vec::new();
        let mut stop_cursor = 0;

        for index in 0..self.lines.len() {
            while stop_cursor < self.stops.len() && self.stops[stop_cursor].line < index {
                stop_cursor += 1;
            }
            let line_start = stop_cursor;
            while stop_cursor < self.stops.len() && self.stops[stop_cursor].line == index {
                stop_cursor += 1;
            }
            let on_line = &self.stops[line_start..stop_cursor];

            let (Some(first), Some(last)) = (on_line.first(), on_line.last()) else {
                continue;
            };

            let from = start.max(first.byte);
            let to = end.min(last.byte);

            let bytes = text.as_bytes();
            let at_line_feed = bytes.get(last.byte) == Some(&b'\n');
            let at_crlf =
                bytes.get(last.byte) == Some(&b'\r') && bytes.get(last.byte + 1) == Some(&b'\n');
            let ends_at_break = at_line_feed || at_crlf;
            let takes_break = ends_at_break && start <= last.byte && end > last.byte;

            if from >= to && !takes_break {
                continue;
            }

            // The x of the last stop at or before a byte.
            let x_at = |byte: usize| {
                on_line
                    .iter()
                    .rev()
                    .find(|stop| stop.byte <= byte)
                    .map_or(first.x, |stop| stop.x)
            };

            let (x0, x1) = if from < to {
                (x_at(from), x_at(to))
            } else {
                (last.x, last.x)
            };
            let left = x0.min(x1);
            let mut right = x0.max(x1);

            if takes_break {
                right += sane_size(size) * 0.3;
            }

            let offset = self.line_offset(index, frame_width, alignment);

            rects.push(Rect::new(
                offset + left,
                self.line_top(index),
                right - left,
                self.line_height,
            ));
        }

        rects
    }
}

/// Parameters for shaping a paragraph inside [`FontLibrary::paragraphs`].
#[derive(Clone, Copy)]
struct ShapeParams<'a> {
    font: FontId,
    size: f32,
    tracking: f32,
    direction: TextDirection,
    features: &'a [FontFeature],
    cache: bool,
}

#[cfg(test)]
mod uncached_tests {
    use super::*;

    #[test]
    fn layout_uncached_shapes_text_without_growing_the_shaping_memo() {
        let (library, font, _) = crate::tests::library();
        let options = LayoutOptions::new(font, 14.0);

        let uncached = library
            .layout_uncached("fps 75.0 · mem 340 MB", &options)
            .expect("uncached layout");
        assert!(!uncached.lines.is_empty());
        assert_eq!(library.shaping.entries.lock().unwrap().len(), 0);

        let cached = library
            .layout("fps 75.0 · mem 340 MB", &options)
            .expect("cached layout");
        assert_eq!(uncached.width(), cached.width());
        assert_eq!(library.shaping.entries.lock().unwrap().len(), 1);
    }

    #[test]
    fn bidi_layout_reorders_mixed_runs_visually_and_keeps_logical_caret_stops() {
        let (library, font, _) = crate::tests::library();
        let text = "abc \u{05D0}\u{05D1}\u{05D2} 123";
        let options = LayoutOptions::new(font, 16.0);
        let layout = library.layout(text, &options).expect("mixed bidi layout");

        assert!(!layout.is_rtl());
        assert_eq!(layout.lines().len(), 1);

        let glyphs = &layout.lines()[0].glyphs;
        let clusters: Vec<usize> = glyphs.iter().map(|g| g.cluster).collect();

        // "abc " (bytes 0..4), then "123" (bytes 11..14), then Hebrew "גבא" visually reversed
        // (bytes 8, 6, 4) with the space (byte 10) at RTL level between Hebrew and numbers.
        let pos_a = clusters.iter().position(|&c| c == 0).unwrap();
        let pos_1 = clusters.iter().position(|&c| c == 11).unwrap();
        let pos_alef = clusters.iter().position(|&c| c == 4).unwrap();
        let pos_gimel = clusters.iter().position(|&c| c == 8).unwrap();

        assert!(pos_a < pos_1, "LTR prefix precedes embedded digits");
        assert!(
            pos_1 < pos_gimel && pos_gimel < pos_alef,
            "digits appear left of RTL Hebrew run whose characters flow right-to-left: {clusters:?}"
        );

        // Caret stops stay sorted monotonically by logical byte offset.
        let stops = layout.caret_stops();
        assert!(stops.windows(2).all(|w| w[0].byte <= w[1].byte));
        assert_eq!(stops.first().unwrap().byte, 0);
        assert_eq!(stops.last().unwrap().byte, text.len());
    }

    #[test]
    fn bidi_layout_explicit_rtl_and_auto_detect_base_direction() {
        let (library, font, _) = crate::tests::library();
        let arabic = "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627} Hi";

        let auto_layout = library
            .layout(arabic, &LayoutOptions::new(font, 16.0))
            .expect("auto rtl");
        assert!(auto_layout.is_rtl());

        let clusters: Vec<usize> = auto_layout.lines()[0]
            .glyphs
            .iter()
            .map(|g| g.cluster)
            .collect();
        let pos_h = clusters
            .iter()
            .position(|&c| c == arabic.find('H').unwrap())
            .unwrap();
        let pos_first_arabic = clusters.iter().position(|&c| c == 0).unwrap();
        assert!(
            pos_h < pos_first_arabic,
            "in an RTL base paragraph, embedded LTR appears to the left of the leading RTL word"
        );

        let mut forced_rtl = LayoutOptions::new(font, 16.0);
        forced_rtl.direction = TextDirection::RightToLeft;
        let rtl_punct = library.layout("abc!", &forced_rtl).expect("forced rtl");
        assert!(rtl_punct.is_rtl());
        let punct_clusters: Vec<usize> = rtl_punct.lines()[0]
            .glyphs
            .iter()
            .map(|g| g.cluster)
            .collect();
        assert_eq!(
            punct_clusters[0], 3,
            "trailing neutral punctuation moves to the visual left under forced RTL base"
        );
    }

    #[test]
    fn bidi_rtl_wrapping_breaks_lines_in_logical_reading_order() {
        let (library, font, _) = crate::tests::library();
        // Two Hebrew words: word1 at byte 0, word2 after the space.
        let text = "\u{05E9}\u{05DC}\u{05D5}\u{05DD} \u{05E2}\u{05D5}\u{05DC}\u{05DD}";
        let space_byte = text.find(' ').unwrap();
        let single = library
            .layout(text, &LayoutOptions::new(font, 16.0))
            .expect("single line");
        let mut wrapped_opts = LayoutOptions::new(font, 16.0);
        wrapped_opts.max_width = Some(single.width() * 0.6);

        let wrapped = library.layout(text, &wrapped_opts).expect("wrapped rtl");
        assert_eq!(wrapped.lines().len(), 2);

        // Line 0 holds the first logical word (bytes < space_byte), line 1 holds the second.
        assert!(
            wrapped.lines()[0]
                .glyphs
                .iter()
                .filter(|g| !g.is_space)
                .all(|g| g.cluster < space_byte)
        );
        assert!(
            wrapped.lines()[1]
                .glyphs
                .iter()
                .all(|g| g.cluster > space_byte)
        );
    }
}

//! Glyph fallback: drawing, from other fonts, what the font of a text has no glyph for.
//!
//! The text is shaped in its own font first. The characters whose glyphs are missing, and the ones
//! that ask to be emoji where the font cannot draw colour, are shaped again in the first font of
//! the chain that has them, and their glyphs replace the first ones.

use crate::FontLibrary;
use crate::emoji::{is_joiner, wants_emoji};
use crate::font::FontId;
use crate::shape::{FontFeature, ShapedGlyph, ShapedRun};
use std::collections::HashSet;
use std::ops::Range;

/// The fonts that draw what a text's own font cannot, and what is known of who draws what.
#[derive(Default)]
pub(crate) struct Fallbacks {
    /// Fonts tried in order for any character.
    pub(crate) chain: Vec<FontId>,
    /// Fonts the app asked to have tried first for emoji.
    pub(crate) emoji: Vec<FontId>,
    /// How many of the first of `emoji` the app named for itself (see `prefer_emoji_font`).
    preferred_emoji: usize,
    /// Fonts that never fall back: their glyphs are icons, not text.
    pub(crate) icons: Vec<FontId>,
    /// The font for a character and whether it is wanted as emoji, once it was looked for.
    pub(crate) found: std::sync::Mutex<std::collections::HashMap<(char, bool), Option<FontId>>>,
    /// Fonts of the chain that are fetched when a glyph that nothing has is one they have.
    lazy: Vec<LazyFallback>,
    /// What is told when one of them is wanted.
    lazy_hook: Option<LazyHook>,
}

/// What is told of a lazy fallback that a character asked for: the `tag` it was added with.
pub type LazyHook = std::sync::Arc<dyn Fn(usize) + Send + Sync>;

struct LazyFallback {
    ranges: Vec<std::ops::RangeInclusive<u32>>,
    tag: usize,
    asked: std::sync::atomic::AtomicBool,
}

impl FontLibrary {
    /// Adds a font to the chain tried, after the ones before it, for characters that the font of a
    /// text does not have.
    pub fn add_fallback(&mut self, font: FontId) {
        self.fallbacks.chain.push(font);
        self.forget_found();
    }

    /// Adds a font to try before the chain for emoji.
    pub fn add_emoji_font(&mut self, font: FontId) {
        self.fallbacks.emoji.push(font);
        self.forget_found();
    }

    /// The emoji fonts, in the order they are tried.
    pub fn emoji_fonts(&self) -> &[FontId] {
        &self.fallbacks.emoji
    }

    /// Adds a font to try for emoji before every other emoji font, and after the fonts that were added
    /// with this: the emoji fonts of an app come before those of the system, in the order the app
    /// named them.
    pub fn prefer_emoji_font(&mut self, font: FontId) {
        let at = self
            .fallbacks
            .preferred_emoji
            .min(self.fallbacks.emoji.len());

        self.fallbacks.emoji.insert(at, font);
        self.fallbacks.preferred_emoji = at + 1;
        self.forget_found();
    }

    /// Adds a font of the chain that is not here yet: `font` (a slot of a font being fetched, the one
    /// for the regular weight) is tried like any other, and has nothing until its data comes. The
    /// first time a character in `ranges` is wanted that no font before it has, the hook set with
    /// [`set_lazy_hook`](Self::set_lazy_hook) is told `tag`, once, so that it can be fetched.
    pub fn add_lazy_fallback(
        &mut self,
        font: FontId,
        ranges: Vec<std::ops::RangeInclusive<u32>>,
        tag: usize,
    ) {
        self.fallbacks.chain.push(font);
        self.fallbacks.lazy.push(LazyFallback {
            ranges,
            tag,
            asked: std::sync::atomic::AtomicBool::new(false),
        });
        self.forget_found();
    }

    /// Sets what is told when a lazy fallback is wanted (see
    /// [`add_lazy_fallback`](Self::add_lazy_fallback)). It may be called from any thread that lays
    /// text out, and must not wait.
    pub fn set_lazy_hook(&mut self, hook: LazyHook) {
        self.fallbacks.lazy_hook = Some(hook);
    }

    /// Asks for the first lazy fallback that has `c` and has not been asked for yet.
    fn ask_lazy(&self, c: char) {
        use std::sync::atomic::Ordering;

        let Some(hook) = &self.fallbacks.lazy_hook else {
            return;
        };

        let wanted = self.fallbacks.lazy.iter().find(|lazy| {
            lazy.ranges.iter().any(|range| range.contains(&(c as u32)))
                && !lazy.asked.load(Ordering::Acquire)
        });

        if let Some(lazy) = wanted
            && !lazy.asked.swap(true, Ordering::AcqRel)
        {
            hook(lazy.tag);
        }
    }

    /// Says that the glyphs of `font` are icons: text in it never falls back to another font.
    pub fn mark_icon_font(&mut self, font: FontId) {
        self.fallbacks.icons.push(font);
        self.shaping.forget();
    }

    /// Forgets which font was found for each character: a font was added, or one that was pending
    /// has its data now, and what had no font may have one.
    pub(crate) fn forget_found(&self) {
        self.shaping.forget();

        if let Ok(mut found) = self.fallbacks.found.lock() {
            found.clear();
        }
    }

    /// Shapes `text` in `font`, and the characters it has no glyph for in the fonts that were added
    /// as fallbacks. Each glyph says the font it is from.
    pub fn shape_with_fallback(&self, font: FontId, text: &str, size: f32) -> Option<ShapedRun> {
        self.shape_with_fallback_and_features(font, text, size, &[])
    }

    /// Shapes `text` in `font` with OpenType `features`, falling back to registered fallback fonts
    /// for missing glyphs.
    pub fn shape_with_fallback_and_features(
        &self,
        font: FontId,
        text: &str,
        size: f32,
        features: &[FontFeature],
    ) -> Option<ShapedRun> {
        self.shape_with_fallback_and_direction(font, text, size, None, features)
    }

    /// Shapes `text` in `font` with an explicit `direction` and OpenType `features`, falling back
    /// to registered fallback fonts for missing glyphs.
    pub(crate) fn shape_with_fallback_and_direction(
        &self,
        font: FontId,
        text: &str,
        size: f32,
        direction: Option<rustybuzz::Direction>,
        features: &[FontFeature],
    ) -> Option<ShapedRun> {
        let mut run = self.shape_with_direction(font, text, size, direction, features)?;
        let has_chain = !self.fallbacks.chain.is_empty() || !self.fallbacks.emoji.is_empty();

        if !has_chain || self.fallbacks.icons.contains(&font) {
            return Some(run);
        }

        let ranges = self.replaced_ranges(font, text, &run.glyphs);

        if ranges.is_empty() {
            return Some(run);
        }

        run.glyphs = self.spliced(text, size, &run.glyphs, &ranges, direction, features);

        Some(run)
    }

    /// The byte ranges of the text to shape again: where a glyph is missing, and where a character
    /// asks to be emoji that the font cannot draw in colour.
    fn replaced_ranges(
        &self,
        font: FontId,
        text: &str,
        glyphs: &[ShapedGlyph],
    ) -> Vec<Range<usize>> {
        let colour = self.has_color_glyphs(font);
        let missing: HashSet<usize> = glyphs
            .iter()
            .filter(|g| g.glyph == 0 && text.as_bytes().get(g.cluster) != Some(&b'\t'))
            .map(|g| g.cluster)
            .collect();
        let mut starts: Vec<usize> = glyphs.iter().map(|g| g.cluster).collect();

        starts.sort_unstable();
        starts.dedup();

        let mut ranges: Vec<Range<usize>> = Vec::new();

        for (position, &start) in starts.iter().enumerate() {
            let end = starts.get(position + 1).copied().unwrap_or(text.len());
            let replace =
                missing.contains(&start) || (!colour && self.asks_for_colour(text, start));

            if !replace {
                continue;
            }

            match ranges.last_mut() {
                Some(last) if last.end == start => last.end = end,
                _ => ranges.push(start..end),
            }
        }

        ranges
    }

    /// Whether the character at `at` is to be drawn as emoji and a font of the chain draws it in
    /// colour, so that a plain glyph of the text's own font is worth replacing.
    fn asks_for_colour(&self, text: &str, at: usize) -> bool {
        let mut chars = text[at..].chars();
        let (Some(c), next) = (chars.next(), chars.next()) else {
            return false;
        };

        wants_emoji(c, next)
            && self
                .font_for(c, true)
                .is_some_and(|found| self.has_color_glyphs(found))
    }

    /// The glyphs with those of each range of the text taken from fallback fonts.
    fn spliced(
        &self,
        text: &str,
        size: f32,
        glyphs: &[ShapedGlyph],
        ranges: &[Range<usize>],
        direction: Option<rustybuzz::Direction>,
        features: &[FontFeature],
    ) -> Vec<ShapedGlyph> {
        let in_range = |cluster: usize| {
            let index = ranges.partition_point(|r| r.end <= cluster);

            ranges
                .get(index)
                .filter(|r| r.contains(&cluster))
                .map(|_| index)
        };

        // Partition the original glyphs by range in one linear pass so each range replacement only
        // inspects its own slice instead of scanning all `glyphs` repeatedly (O(N) instead of O(N^2)).
        let mut by_range: Vec<Vec<ShapedGlyph>> = vec![Vec::new(); ranges.len()];

        for glyph in glyphs {
            if let Some(index) = in_range(glyph.cluster) {
                by_range[index].push(*glyph);
            }
        }

        let mut out = Vec::with_capacity(glyphs.len());
        let mut done = vec![false; ranges.len()];

        for glyph in glyphs {
            let Some(index) = in_range(glyph.cluster) else {
                out.push(*glyph);

                continue;
            };

            if std::mem::replace(&mut done[index], true) {
                continue;
            }

            let own = &by_range[index];
            let descending = match direction {
                Some(rustybuzz::Direction::RightToLeft) => true,
                Some(rustybuzz::Direction::LeftToRight) => false,
                _ => own
                    .last()
                    .zip(own.first())
                    .is_some_and(|(last, first)| last.cluster < first.cluster),
            };

            out.extend(self.replacement(text, size, &ranges[index], own, descending, features));
        }

        out
    }

    /// The glyphs for the text in `range`: from the fallback font of each character, and the glyphs
    /// the text's own font made for what no font has.
    fn replacement(
        &self,
        text: &str,
        size: f32,
        range: &Range<usize>,
        own: &[ShapedGlyph],
        descending: bool,
        features: &[FontFeature],
    ) -> Vec<ShapedGlyph> {
        let mut pieces = self.pieces(text, range);
        // For RTL runs, visual order reverses the order of logical pieces, while each shaped piece
        // (or slice of `own`) is already emitted in RTL visual order — reversing `glyphs` again
        // would flip Arabic/Hebrew backwards into LTR order.
        if descending {
            pieces.reverse();
        }
        let direction = Some(if descending {
            rustybuzz::Direction::RightToLeft
        } else {
            rustybuzz::Direction::LeftToRight
        });
        let mut glyphs = Vec::new();
        let mut own_cursor = 0;

        for (font, bytes) in pieces {
            match font {
                Some(font) => {
                    let Some(shaped) = self.shape_with_direction(
                        font,
                        &text[bytes.clone()],
                        size,
                        direction,
                        features,
                    ) else {
                        continue;
                    };

                    glyphs.extend(shaped.glyphs.into_iter().map(|mut g| {
                        g.cluster += bytes.start;

                        g
                    }));
                }
                None => {
                    // Advance monotonically through `own` (which is ordered ascending when LTR and
                    // descending when RTL, matching `pieces`).
                    while own_cursor < own.len() {
                        let cluster = own[own_cursor].cluster;
                        let before = if descending {
                            cluster >= bytes.end
                        } else {
                            cluster < bytes.start
                        };
                        if before {
                            own_cursor += 1;
                        } else {
                            break;
                        }
                    }

                    while own_cursor < own.len() && bytes.contains(&own[own_cursor].cluster) {
                        glyphs.push(own[own_cursor]);
                        own_cursor += 1;
                    }
                }
            }
        }

        glyphs
    }

    /// The text of `range` split into pieces by the font that draws them: `None` for characters
    /// that no font has. A joiner stays with the character before it, and is dropped when it is
    /// the first of the range and has no font.
    fn pieces(&self, text: &str, range: &Range<usize>) -> Vec<(Option<FontId>, Range<usize>)> {
        let mut pieces: Vec<(Option<FontId>, Range<usize>)> = Vec::new();
        let mut chars = text[range.clone()].char_indices().peekable();

        while let Some((offset, c)) = chars.next() {
            let at = range.start + offset;
            let next = chars.peek().map(|&(_, next)| next);
            let end = at + c.len_utf8();

            if is_joiner(c)
                && let Some(last) = pieces.last_mut()
            {
                last.1.end = end;

                continue;
            }

            let font = self.font_for_shaping(c, next);

            match pieces.last_mut() {
                Some(last) if last.0 == font => last.1.end = end,
                _ => pieces.push((font, at..end)),
            }
        }

        pieces
            .retain(|(font, bytes)| font.is_some() || !text[bytes.clone()].chars().all(is_joiner));

        pieces
    }

    fn font_for_shaping(&self, c: char, next: Option<char>) -> Option<FontId> {
        self.font_for(c, wants_emoji(c, next))
    }

    /// The first font that draws `c`: for emoji, the emoji fonts and then the chain, one that draws
    /// it in colour before any that draws it plain. `None` when no font has it.
    pub(crate) fn font_for(&self, c: char, emoji: bool) -> Option<FontId> {
        if let Ok(found) = self.fallbacks.found.lock()
            && let Some(known) = found.get(&(c, emoji))
        {
            return *known;
        }

        let found = self.search(c, emoji);

        if found.is_none() && !emoji {
            self.ask_lazy(c);
        }

        if let Ok(mut cache) = self.fallbacks.found.lock() {
            if cache.len() >= 16_384 {
                cache.clear();
            }
            cache.insert((c, emoji), found);
        }

        found
    }

    /// Emoji fonts answer for emoji and nothing else: for plain text only the chain is asked.
    fn search(&self, c: char, emoji: bool) -> Option<FontId> {
        if !emoji {
            return self
                .fallbacks
                .chain
                .iter()
                .copied()
                .find(|&f| self.draws(f, c));
        }

        let all = || {
            self.fallbacks
                .emoji
                .iter()
                .chain(&self.fallbacks.chain)
                .copied()
        };
        let coloured = all().find(|&f| self.has_color_glyphs(f) && self.draws(f, c));

        coloured.or_else(|| all().find(|&f| self.draws(f, c)))
    }
}

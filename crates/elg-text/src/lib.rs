//! Fonts, shaping, layout and glyph distance fields.

mod atlas;
mod bidi;
mod bitmap;
mod boundaries;
mod cache;
mod colour;
mod describe;
mod emoji;
mod fallback;
mod field;
mod font;
mod font_file;
mod glyph_cache;
mod layout;
mod shape;
mod styled;
mod worker;
mod wrap;

pub use atlas::{AtlasPacker, GlyphKey, INITIAL_SIDE, MAX_SIDE, Placed, Slot};
pub use bidi::{BidiRun, TextDirection, mirrored_char};
pub use bitmap::BitmapGlyph;
pub use boundaries::{character_boundary, paragraph_around, word_around};
pub use colour::{ColourColour, ColourFill, ColourGlyph, ColourPaint, ColourStop};
pub use describe::{FontFace, MOST_WEIGHTS, describe_font};
pub use fallback::LazyHook;
pub use field::{FIELD_EM_PIXELS, FIELD_PADDING, FIELD_RANGE, FieldKind, GlyphField};
pub use font::{FontDescription, FontId, FontLibrary, Metrics, Weight};
pub use glyph_cache::{CacheKey, GlyphCache, stable_hash};
pub use layout::{
    CaretStop, LaidGlyph, LayoutOptions, Line, TextAlignment, TextLayout, TruncationMode,
};
pub use shape::{FontFeature, ShapedGlyph, ShapedRun};
pub use styled::StyledRun;
pub use worker::{GlyphWorker, Waker};
pub use wrap::{BreakGlyph, FIT_TOLERANCE, LineRange, breaks_anywhere, trimmed_width, wrap};

#[cfg(test)]
mod bitmap_tests;
#[cfg(test)]
mod colour_tests;
#[cfg(test)]
mod fallback_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod styled_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod variable_tests;

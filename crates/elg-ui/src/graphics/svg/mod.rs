//! Pure-Rust SVG vector document parser and GPU path renderer.

mod color;
mod parse;
mod transform;
mod view;
mod xml;

pub use parse::SvgDocument;
pub use view::{Svg, SvgSource};

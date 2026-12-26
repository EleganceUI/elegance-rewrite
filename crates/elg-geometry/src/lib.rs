//! Geometry for Elegance: points, rectangles, layout types and vector paths.

mod path;
mod transform;
mod types;

pub use path::{
    FillRule, LineCap, LineJoin, Path, Polyline, Segment, StrokeAlignment, StrokeStyle,
};
pub use transform::Transform2D;
pub use types::{
    Alignment, Axis, CornerRadii, EdgeInsets, Edges, HorizontalAlignment, PixelSize, Point,
    ProposedSize, Rect, Size, VerticalAlignment,
};

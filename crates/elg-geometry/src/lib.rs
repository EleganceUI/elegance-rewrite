//! Geometry for Elegance: points, rectangles, layout types and vector paths.

mod path;
mod transform;
mod types;

pub use path::{FillRule, LineCap, LineJoin, Path, Polyline, Segment, StrokeStyle};
pub use transform::Transform2D;
pub use types::{
    Alignment, Axis, BorderWidth, CornerRadii, CornerStyle, EdgeInsets, Edges, HorizontalAlignment,
    PixelSize, Point, ProposedSize, Rect, Size, VerticalAlignment,
};

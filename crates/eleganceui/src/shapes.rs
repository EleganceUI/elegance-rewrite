//! The shapes that are made by a call of the DSL and are not types of the UI layer: `RoundedRectangle(8)`,
//! `PathShape(path, options)` and `CustomShape(draw, .non_zero)`.

use crate::dsl::ElgNew;
use elg_geometry::FillRule;
use elg_geometry::{Path, Rect};
pub use elg_ui::IntoRadii;
use elg_ui::{PathShapeOptions, Shape};

/// `RoundedRectangle(8)` of the DSL: a rectangle with rounded corners, with one radius or one for each
/// corner, which is a [`Shape`].
pub struct RoundedRectangle {
    _private: (),
}

impl<R: IntoRadii> ElgNew<(R,)> for RoundedRectangle {
    type Out = Shape;

    fn elg_new((radii,): (R,)) -> Shape {
        Shape::rounded_rectangle_radii(radii.into_radii())
    }
}

/// `PathShape(path, options)` of the DSL: a vector path, which is a [`Shape`].
pub struct PathShape {
    _private: (),
}

impl ElgNew<(Path, PathShapeOptions)> for PathShape {
    type Out = Shape;

    fn elg_new((path, options): (Path, PathShapeOptions)) -> Shape {
        Shape::path(path, options)
    }
}

/// `CustomShape(draw, .non_zero)` of the DSL: a shape whose path is made again for each size, which is
/// a [`Shape`].
pub struct CustomShape {
    _private: (),
}

impl<F: Fn(Rect) -> Path + 'static> ElgNew<(F,)> for CustomShape {
    type Out = Shape;

    fn elg_new((path,): (F,)) -> Shape {
        Shape::custom(path, FillRule::NonZero)
    }
}

impl<F: Fn(Rect) -> Path + 'static, R: Into<FillRule>> ElgNew<(F, R)> for CustomShape {
    type Out = Shape;

    fn elg_new((path, rule): (F, R)) -> Shape {
        Shape::custom(path, rule.into())
    }
}

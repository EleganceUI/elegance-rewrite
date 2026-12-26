//! The shapes that are made by a call of the DSL and are not types of the UI layer: `RoundedRectangle(8)`,
//! `PathShape(path, options)` and `CustomShape(draw, .non_zero)`.

use crate::dsl::ElgNew;
use elg_geometry::{CornerRadii, CornerStyle, FillRule, Path, Rect};
use elg_ui::{PathShapeOptions, Shape};

/// What is a rounding of the corners of a rectangle: one radius for all of them, or the radius of each.
pub trait IntoRadii {
    fn into_radii(self) -> CornerRadii;
}

impl IntoRadii for CornerRadii {
    fn into_radii(self) -> CornerRadii {
        self
    }
}

macro_rules! radii_of_numbers {
    ($($t:ty),*) => {$(
        impl IntoRadii for $t {
            fn into_radii(self) -> CornerRadii {
                CornerRadii::all(self as f32)
            }
        }
    )*};
}

radii_of_numbers!(f32, f64, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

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

impl<R: IntoRadii, S: Into<CornerStyle>> ElgNew<(R, S)> for RoundedRectangle {
    type Out = Shape;

    fn elg_new((radii, style): (R, S)) -> Shape {
        Shape::rounded_rectangle_with_style(radii.into_radii(), style.into())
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

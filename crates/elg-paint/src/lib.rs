//! Colours, colour filters and the other paint types the renderer draws with.

mod color;
mod effects;
mod gradient;
mod matrix;

pub use color::{Color, ColorSpace, linear_to_srgb, srgb_to_linear};
pub use effects::{BlendMode, LayerTransform, Shadow, TextShadow, TextStroke};
pub use gradient::{
    AngularGradient, BackdropFill, EllipticalGradient, GradientStop, LinearGradient,
    RadialGradient, ShapeStyle, SpreadMode, Stops, UnitPoint, linear_premultiplied_to_srgb,
};
pub use matrix::ColorMatrix;

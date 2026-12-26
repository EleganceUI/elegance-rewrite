//! Gradients and the paint a shape can be filled with.

use crate::color::mix_linear_premultiplied_in;
use crate::{Color, ColorSpace, linear_to_srgb};
use elg_animation::Interpolate;
use elg_geometry::Point;

/// How a gradient maps positions outside the 0 to 1 stop range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpreadMode {
    /// Extends the first and last stop colours past the ends.
    #[default]
    Pad,
    /// Repeats the 0 to 1 gradient pattern.
    Repeat,
    /// Mirrors the 0 to 1 gradient pattern back and forth.
    Reflect,
}

impl SpreadMode {
    /// Maps an unclamped gradient position into `0.0..=1.0` according to this spread mode.
    pub fn apply(self, t: f32) -> f32 {
        if !t.is_finite() {
            return 0.0;
        }

        match self {
            Self::Pad => t.clamp(0.0, 1.0),
            Self::Repeat => (t - t.floor()).clamp(0.0, 1.0),
            Self::Reflect => {
                let m = t - (t * 0.5).floor() * 2.0;
                (1.0 - (m - 1.0).abs()).clamp(0.0, 1.0)
            }
        }
    }
}

/// A position relative to the bounds of the shape being filled: `(0, 0)` is the top-leading
/// corner and `(1, 1)` the bottom-trailing one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitPoint {
    /// Horizontal fraction, 0 at the leading edge.
    pub x: f32,
    /// Vertical fraction, 0 at the top edge.
    pub y: f32,
}

impl Default for UnitPoint {
    /// The centre.
    fn default() -> Self {
        Self::CENTER
    }
}

impl UnitPoint {
    /// The centre.
    pub const CENTER: Self = Self::new(0.5, 0.5);
    /// The middle of the top edge.
    pub const TOP: Self = Self::new(0.5, 0.0);
    /// The middle of the bottom edge.
    pub const BOTTOM: Self = Self::new(0.5, 1.0);
    /// The middle of the leading edge.
    pub const LEADING: Self = Self::new(0.0, 0.5);
    /// The middle of the trailing edge.
    pub const TRAILING: Self = Self::new(1.0, 0.5);
    /// The top-leading corner.
    pub const TOP_LEADING: Self = Self::new(0.0, 0.0);
    /// The top-trailing corner.
    pub const TOP_TRAILING: Self = Self::new(1.0, 0.0);
    /// The bottom-leading corner.
    pub const BOTTOM_LEADING: Self = Self::new(0.0, 1.0);
    /// The bottom-trailing corner.
    pub const BOTTOM_TRAILING: Self = Self::new(1.0, 1.0);

    /// A point from its two fractions.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// The point inside `bounds`.
    pub fn resolve(self, bounds: elg_geometry::Rect) -> Point {
        Point::new(
            bounds.x + self.x * bounds.width,
            bounds.y + self.y * bounds.height,
        )
    }
}

/// A colour at a position along a gradient, `location` running 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    /// The colour at `location`.
    pub color: Color,
    /// Where along the gradient, 0 to 1.
    pub location: f32,
}

impl GradientStop {
    /// A stop of `color` at `location`.
    pub const fn new(color: Color, location: f32) -> Self {
        Self { color, location }
    }
}

/// Stops from the stops themselves.
impl From<Vec<GradientStop>> for Stops {
    fn from(stops: Vec<GradientStop>) -> Self {
        Self(stops)
    }
}

/// Colours along a gradient. Stops need not be sorted; the end colours continue past the first and
/// last stop.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stops(pub Vec<GradientStop>);

impl Stops {
    /// Evenly spaced stops from any number of colours.
    pub fn of(colors: impl IntoIterator<Item = Color>) -> Self {
        Self::evenly(&colors.into_iter().collect::<Vec<_>>())
    }

    /// Evenly spaced stops from `colors`.
    pub fn evenly(colors: &[Color]) -> Self {
        let last = colors.len().saturating_sub(1).max(1) as f32;
        Self(
            colors
                .iter()
                .enumerate()
                .map(|(i, &color)| GradientStop::new(color, i as f32 / last))
                .collect(),
        )
    }

    /// The stops ordered by location, with NaN locations treated as 0.
    pub fn sorted(&self) -> Vec<GradientStop> {
        let mut stops: Vec<GradientStop> = self
            .0
            .iter()
            .map(|s| GradientStop {
                location: if s.location.is_nan() { 0.0 } else { s.location },
                ..*s
            })
            .collect();
        stops.sort_by(|a, b| a.location.total_cmp(&b.location));
        stops
    }

    /// The colour at `t` as `[r, g, b, a]` in linear light, premultiplied. Stops are mixed in
    /// premultiplied sRGB, which is how CSS gradients behave. `t` outside 0 to 1 gives the end
    /// colours; no stops give transparent.
    pub fn linear_premultiplied_at(&self, t: f32) -> [f32; 4] {
        self.linear_premultiplied_at_in(t, SpreadMode::Pad, ColorSpace::Srgb)
    }

    /// The colour at `t` as `[r, g, b, a]` in linear light, premultiplied, after applying `spread`
    /// and interpolating between adjacent stops in `space`.
    pub fn linear_premultiplied_at_in(
        &self,
        t: f32,
        spread: SpreadMode,
        space: ColorSpace,
    ) -> [f32; 4] {
        let stops = self.sorted();
        let t = spread.apply(t);

        match stops.as_slice() {
            [] => [0.0; 4],
            [only] => only.color.to_linear_premultiplied(),
            [first, ..] if t <= first.location => first.color.to_linear_premultiplied(),
            [.., last] if t >= last.location => last.color.to_linear_premultiplied(),
            _ => {
                let upper = stops
                    .iter()
                    .position(|s| s.location >= t)
                    .unwrap_or(stops.len() - 1);
                let (a, b) = (stops[upper - 1], stops[upper]);
                let span = b.location - a.location;
                let k = if span > 0.0 && span.is_finite() {
                    ((t - a.location) / span).clamp(0.0, 1.0)
                } else if !a.location.is_finite() && b.location.is_finite() {
                    1.0
                } else if a.location.is_finite() && !b.location.is_finite() {
                    0.0
                } else {
                    1.0
                };

                mix_linear_premultiplied_in(a.color, b.color, k, space)
            }
        }
    }
}

/// Converts a linear premultiplied colour back to straight sRGB. Used by tests and the CPU
/// fallbacks.
pub fn linear_premultiplied_to_srgb([r, g, b, a]: [f32; 4]) -> Color {
    if !(a > 0.0 && a.is_finite()) {
        return Color::CLEAR;
    }
    let a = a.min(1.0);
    Color::new(
        linear_to_srgb(r / a),
        linear_to_srgb(g / a),
        linear_to_srgb(b / a),
        a,
    )
}

/// Start and end unit points for a CSS linear gradient angle in degrees: `0` is bottom-to-top,
/// `90` is left-to-right, `180` is top-to-bottom, and `270` is right-to-left, sized by the
/// corner-projected gradient line in unit space.
fn angle_endpoints(degrees: f32) -> (UnitPoint, UnitPoint) {
    let rad = if degrees.is_finite() {
        degrees.to_radians()
    } else {
        0.0
    };
    let (sin, cos) = rad.sin_cos();
    let dx = sin;
    let dy = -cos;
    let half_length = 0.5 * (sin.abs() + cos.abs());

    (
        UnitPoint::new(0.5 - half_length * dx, 0.5 - half_length * dy),
        UnitPoint::new(0.5 + half_length * dx, 0.5 + half_length * dy),
    )
}

/// Colours that change along a line between two points.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearGradient {
    /// The colours.
    pub stops: Stops,
    /// Where location 0 is.
    pub start: UnitPoint,
    /// Where location 1 is.
    pub end: UnitPoint,
    /// How positions outside 0 to 1 are mapped.
    pub spread: SpreadMode,
    /// Colour space used to blend adjacent stops.
    pub color_space: ColorSpace,
}

impl LinearGradient {
    /// A gradient of `stops` from `start` to `end`.
    pub fn new(stops: impl Into<Stops>, start: UnitPoint, end: UnitPoint) -> Self {
        Self {
            stops: stops.into(),
            start,
            end,
            spread: SpreadMode::Pad,
            color_space: ColorSpace::Srgb,
        }
    }

    /// A gradient of `stops` oriented by CSS `degrees`: `0` runs bottom-to-top, `90` left-to-right,
    /// `180` top-to-bottom, and `270` right-to-left, with endpoints projected to the unit corners.
    pub fn angle(degrees: f32, stops: impl Into<Stops>) -> Self {
        let (start, end) = angle_endpoints(degrees);

        Self::new(stops, start, end)
    }

    /// Evenly spaced colours, from the top to the bottom.
    pub fn colors(colors: impl IntoIterator<Item = Color>) -> Self {
        Self::new(Stops::of(colors), UnitPoint::TOP, UnitPoint::BOTTOM)
    }

    /// The same gradient from `start` to `end`.
    pub fn from_to(mut self, start: impl Into<UnitPoint>, end: impl Into<UnitPoint>) -> Self {
        self.start = start.into();
        self.end = end.into();

        self
    }

    /// The same gradient oriented by CSS `degrees`.
    pub fn with_angle(mut self, degrees: f32) -> Self {
        let (start, end) = angle_endpoints(degrees);
        self.start = start;
        self.end = end;

        self
    }

    /// The same gradient with `spread` outside 0 to 1.
    pub fn spread(mut self, spread: impl Into<SpreadMode>) -> Self {
        self.spread = spread.into();

        self
    }

    /// The same gradient blending stops in `color_space`.
    pub fn color_space(mut self, color_space: impl Into<ColorSpace>) -> Self {
        self.color_space = color_space.into();

        self
    }
}

/// Colours that change with the distance from a centre, in points.
#[derive(Debug, Clone, PartialEq)]
pub struct RadialGradient {
    /// The colours.
    pub stops: Stops,
    /// The centre.
    pub center: UnitPoint,
    /// The distance at location 0, in points.
    pub start_radius: f32,
    /// The distance at location 1, in points.
    pub end_radius: f32,
    /// How positions outside 0 to 1 are mapped.
    pub spread: SpreadMode,
    /// Colour space used to blend adjacent stops.
    pub color_space: ColorSpace,
}

impl RadialGradient {
    /// A gradient of `stops` around `center`, from `start_radius` to `end_radius` points.
    pub fn new(
        stops: impl Into<Stops>,
        center: UnitPoint,
        start_radius: f32,
        end_radius: f32,
    ) -> Self {
        Self {
            stops: stops.into(),
            center,
            start_radius,
            end_radius,
            spread: SpreadMode::Pad,
            color_space: ColorSpace::Srgb,
        }
    }

    /// Evenly spaced colours from the centre out to 100 points.
    pub fn colors(colors: impl IntoIterator<Item = Color>) -> Self {
        Self::new(Stops::of(colors), UnitPoint::CENTER, 0.0, 100.0)
    }

    /// The same gradient with `spread` outside 0 to 1.
    pub fn spread(mut self, spread: impl Into<SpreadMode>) -> Self {
        self.spread = spread.into();

        self
    }

    /// The same gradient blending stops in `color_space`.
    pub fn color_space(mut self, color_space: impl Into<ColorSpace>) -> Self {
        self.color_space = color_space.into();

        self
    }
}

/// Like [`RadialGradient`], but the distances are fractions of the shape's width and height, so
/// the rings are ellipses.
#[derive(Debug, Clone, PartialEq)]
pub struct EllipticalGradient {
    /// The colours.
    pub stops: Stops,
    /// The centre.
    pub center: UnitPoint,
    /// The distance at location 0, as a fraction of the size.
    pub start_radius: f32,
    /// The distance at location 1, as a fraction of the size.
    pub end_radius: f32,
    /// How positions outside 0 to 1 are mapped.
    pub spread: SpreadMode,
    /// Colour space used to blend adjacent stops.
    pub color_space: ColorSpace,
}

impl EllipticalGradient {
    /// A gradient of `stops` around `center`, from `start_radius` to `end_radius` as fractions of
    /// the size of what is filled.
    pub fn new(
        stops: impl Into<Stops>,
        center: UnitPoint,
        start_radius: f32,
        end_radius: f32,
    ) -> Self {
        Self {
            stops: stops.into(),
            center,
            start_radius,
            end_radius,
            spread: SpreadMode::Pad,
            color_space: ColorSpace::Srgb,
        }
    }

    /// Evenly spaced colours from the centre out to the edges.
    pub fn colors(colors: impl IntoIterator<Item = Color>) -> Self {
        Self::new(Stops::of(colors), UnitPoint::CENTER, 0.0, 0.5)
    }

    /// The same gradient with `spread` outside 0 to 1.
    pub fn spread(mut self, spread: impl Into<SpreadMode>) -> Self {
        self.spread = spread.into();

        self
    }

    /// The same gradient blending stops in `color_space`.
    pub fn color_space(mut self, color_space: impl Into<ColorSpace>) -> Self {
        self.color_space = color_space.into();

        self
    }
}

/// Colours that change with the angle around a centre, clockwise on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct AngularGradient {
    /// The colours.
    pub stops: Stops,
    /// The centre.
    pub center: UnitPoint,
    /// The angle at location 0, in degrees.
    pub start_angle: f32,
    /// The angle at location 1, in degrees.
    pub end_angle: f32,
    /// How positions outside 0 to 1 are mapped.
    pub spread: SpreadMode,
    /// Colour space used to blend adjacent stops.
    pub color_space: ColorSpace,
}

impl AngularGradient {
    /// A gradient of `stops` around `center`, from `start_angle` to `end_angle` in degrees.
    pub fn new(
        stops: impl Into<Stops>,
        center: UnitPoint,
        start_angle: f32,
        end_angle: f32,
    ) -> Self {
        Self {
            stops: stops.into(),
            center,
            start_angle,
            end_angle,
            spread: SpreadMode::Pad,
            color_space: ColorSpace::Srgb,
        }
    }

    /// Evenly spaced colours, a full turn around the centre.
    pub fn colors(colors: impl IntoIterator<Item = Color>) -> Self {
        Self::new(Stops::of(colors), UnitPoint::CENTER, 0.0, 360.0)
    }

    /// The same gradient from `start` to `end` degrees.
    pub fn angles(mut self, start: f32, end: f32) -> Self {
        self.start_angle = start;
        self.end_angle = end;

        self
    }

    /// The same gradient with `spread` outside 0 to 1.
    pub fn spread(mut self, spread: impl Into<SpreadMode>) -> Self {
        self.spread = spread.into();

        self
    }

    /// The same gradient blending stops in `color_space`.
    pub fn color_space(mut self, color_space: impl Into<ColorSpace>) -> Self {
        self.color_space = color_space.into();

        self
    }
}

/// A blurred copy of what is behind the shape, optionally adjusted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropFill {
    /// Blur radius in points.
    pub blur: f32,
    /// Saturation, 1 for none.
    pub saturation: f32,
    /// Added brightness, 0 for none.
    pub brightness: f32,
    /// Film-grain amount, 0 for none.
    pub noise: f32,
    /// What a renderer that draws fewer effects fills the shape with instead of a blur: the
    /// theme's background colour in the window's colour scheme. The view layer sets it.
    pub tint: Color,
}

impl Default for BackdropFill {
    fn default() -> Self {
        Self {
            blur: 20.0,
            saturation: 1.0,
            brightness: 0.0,
            noise: 0.0,
            tint: Color::WHITE,
        }
    }
}

/// What a shape is filled with.
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeStyle {
    /// A single colour.
    Color(Color),
    /// A linear gradient.
    Linear(LinearGradient),
    /// A radial gradient.
    Radial(RadialGradient),
    /// An elliptical gradient.
    Elliptical(EllipticalGradient),
    /// An angular gradient.
    Angular(AngularGradient),
    /// A blurred backdrop.
    Backdrop(BackdropFill),
}

impl Default for ShapeStyle {
    fn default() -> Self {
        Self::Color(Color::CLEAR)
    }
}

impl From<Color> for ShapeStyle {
    fn from(color: Color) -> Self {
        Self::Color(color)
    }
}

impl Interpolate for ShapeStyle {
    /// Colours blend, backdrops blend field by field, anything else snaps to the target.
    fn interpolate(&self, to: &Self, t: f64) -> Self {
        match (self, to) {
            (Self::Color(a), Self::Color(b)) => Self::Color(a.interpolate(b, t)),
            (Self::Backdrop(a), Self::Backdrop(b)) => Self::Backdrop(BackdropFill {
                blur: a.blur.interpolate(&b.blur, t),
                saturation: a.saturation.interpolate(&b.saturation, t),
                brightness: a.brightness.interpolate(&b.brightness, t),
                noise: a.noise.interpolate(&b.noise, t),
                tint: a.tint.interpolate(&b.tint, t),
            }),
            _ => to.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::srgb_to_linear;

    #[test]
    fn a_gradient_of_colours_has_them_evenly_spaced_with_the_defaults_of_its_kind() {
        let colours = [Color::BLACK, Color::WHITE, Color::CLEAR];
        let linear = LinearGradient::colors(colours);

        assert_eq!(
            linear
                .stops
                .0
                .iter()
                .map(|s| s.location)
                .collect::<Vec<_>>(),
            [0.0, 0.5, 1.0]
        );
        assert_eq!(
            (linear.start, linear.end),
            (UnitPoint::TOP, UnitPoint::BOTTOM)
        );

        let radial = RadialGradient::colors(colours);

        assert_eq!(
            (radial.center, radial.start_radius, radial.end_radius),
            (UnitPoint::CENTER, 0.0, 100.0)
        );

        let elliptical = EllipticalGradient::colors(colours);

        assert_eq!((elliptical.start_radius, elliptical.end_radius), (0.0, 0.5));

        let angular = AngularGradient::colors(colours);

        assert_eq!((angular.start_angle, angular.end_angle), (0.0, 360.0));
        // One colour sits at the start, and none gives no stops.
        assert_eq!(
            LinearGradient::colors([Color::WHITE]).stops.0[0].location,
            0.0
        );
        assert!(LinearGradient::colors([]).stops.0.is_empty());
    }

    #[test]
    fn a_gradient_is_moved_with_from_to_and_angles_and_the_corners_are_the_corners() {
        let linear = LinearGradient::colors([Color::BLACK, Color::WHITE])
            .from_to(UnitPoint::LEADING, UnitPoint::BOTTOM_TRAILING);

        assert_eq!(
            (linear.start, linear.end),
            (UnitPoint::LEADING, UnitPoint::new(1.0, 1.0))
        );

        let angular = AngularGradient::colors([Color::BLACK, Color::WHITE]).angles(-90.0, 90.0);

        assert_eq!((angular.start_angle, angular.end_angle), (-90.0, 90.0));
        assert_eq!(UnitPoint::TOP_LEADING, UnitPoint::new(0.0, 0.0));
        assert_eq!(UnitPoint::TOP_TRAILING, UnitPoint::new(1.0, 0.0));
        assert_eq!(UnitPoint::BOTTOM_LEADING, UnitPoint::new(0.0, 1.0));
    }

    fn stops(colors: &[(Color, f32)]) -> Stops {
        Stops(
            colors
                .iter()
                .map(|&(c, l)| GradientStop::new(c, l))
                .collect(),
        )
    }

    #[test]
    fn the_end_colours_continue_past_the_first_and_last_stop() {
        let s = stops(&[(Color::BLACK, 0.25), (Color::WHITE, 0.75)]);
        assert_eq!(s.linear_premultiplied_at(0.0), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(s.linear_premultiplied_at(1.0), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(s.linear_premultiplied_at(f32::NAN), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn stops_mix_in_srgb_then_convert_to_linear() {
        let s = Stops::evenly(&[Color::BLACK, Color::WHITE]);
        let [r, g, b, a] = s.linear_premultiplied_at(0.5);
        let expected = srgb_to_linear(0.5);
        assert!(
            (r - expected).abs() < 1e-6
                && (g - expected).abs() < 1e-6
                && (b - expected).abs() < 1e-6
                && a == 1.0
        );
    }

    #[test]
    fn stops_are_sorted_and_mixing_is_premultiplied() {
        let unsorted = stops(&[(Color::WHITE, 1.0), (Color::CLEAR, 0.0)]);
        // Half way from transparent to white is half-opaque white, not gray: the colour channels
        // of a transparent stop do not count.
        let [r, _, _, a] = unsorted.linear_premultiplied_at(0.5);
        assert_eq!(a, 0.5);
        assert!(
            (r - 0.5).abs() < 1e-6,
            "premultiplied white at half alpha is 0.5, got {r}"
        );
    }

    #[test]
    fn no_stops_and_one_stop() {
        assert_eq!(Stops::default().linear_premultiplied_at(0.5), [0.0; 4]);
        assert_eq!(
            Stops::evenly(&[Color::WHITE]).linear_premultiplied_at(0.3),
            [1.0; 4]
        );
    }

    #[test]
    fn unit_points_resolve_inside_bounds() {
        let p = UnitPoint::new(0.25, 1.0).resolve(elg_geometry::Rect::new(10.0, 20.0, 40.0, 10.0));
        assert_eq!((p.x, p.y), (20.0, 30.0));
    }

    #[test]
    fn shape_styles_blend_colours_and_backdrops_and_snap_otherwise() {
        let a = ShapeStyle::Color(Color::BLACK);
        let b = ShapeStyle::Color(Color::WHITE);
        assert_eq!(
            a.interpolate(&b, 0.5),
            ShapeStyle::Color(Color::rgb(0.5, 0.5, 0.5))
        );
        let backdrop = ShapeStyle::Backdrop(BackdropFill {
            blur: 10.0,
            ..BackdropFill::default()
        });
        let more = ShapeStyle::Backdrop(BackdropFill {
            blur: 30.0,
            ..BackdropFill::default()
        });
        let ShapeStyle::Backdrop(mid) = backdrop.interpolate(&more, 0.5) else {
            panic!("not a backdrop")
        };
        assert_eq!(mid.blur, 20.0);
        assert_eq!(a.interpolate(&backdrop, 0.1), backdrop);
    }

    #[test]
    fn infinite_stop_locations_and_nan_alpha_never_produce_nan() {
        let inf_stops = stops(&[
            (Color::BLACK, f32::NEG_INFINITY),
            (Color::WHITE, f32::INFINITY),
        ]);
        let sample = inf_stops.linear_premultiplied_at(0.5);
        assert!(sample.iter().all(|v| v.is_finite()));

        let neg_inf_to_finite = stops(&[(Color::BLACK, f32::NEG_INFINITY), (Color::WHITE, 1.0)]);
        let sample2 = neg_inf_to_finite.linear_premultiplied_at(0.5);
        assert!(sample2.iter().all(|v| v.is_finite()));

        let bad_alpha = stops(&[
            (Color::new(1.0, 0.0, 0.0, f32::NAN), 0.0),
            (Color::new(0.0, 1.0, 0.0, 3.0), 1.0),
        ]);
        let sample3 = bad_alpha.linear_premultiplied_at(0.5);
        assert!(sample3.iter().all(|v| v.is_finite()) && sample3[3] <= 1.0);
        assert_eq!(
            linear_premultiplied_to_srgb([1.0, 0.0, 0.0, f32::NAN]),
            Color::CLEAR
        );
    }

    #[test]
    fn linear_gradient_angle_follows_css_cardinal_and_corner_projected_semantics() {
        let near_pt =
            |a: UnitPoint, b: UnitPoint| (a.x - b.x).abs() < 1e-5 && (a.y - b.y).abs() < 1e-5;
        let stops = Stops::evenly(&[Color::BLACK, Color::WHITE]);

        let up = LinearGradient::angle(0.0, stops.clone());
        assert!(near_pt(up.start, UnitPoint::BOTTOM) && near_pt(up.end, UnitPoint::TOP));

        let right = LinearGradient::angle(90.0, stops.clone());
        assert!(
            near_pt(right.start, UnitPoint::LEADING) && near_pt(right.end, UnitPoint::TRAILING)
        );

        let down = LinearGradient::angle(180.0, stops.clone());
        assert!(near_pt(down.start, UnitPoint::TOP) && near_pt(down.end, UnitPoint::BOTTOM));

        let left = LinearGradient::angle(270.0, stops.clone());
        assert!(near_pt(left.start, UnitPoint::TRAILING) && near_pt(left.end, UnitPoint::LEADING));

        let diag = LinearGradient::angle(45.0, stops.clone());
        assert!(
            near_pt(diag.start, UnitPoint::BOTTOM_LEADING)
                && near_pt(diag.end, UnitPoint::TOP_TRAILING)
        );

        // At 30 degrees, the top-right corner (1, 0) projects onto location 1.0 and bottom-left (0, 1) onto 0.0.
        let tilted = LinearGradient::angle(30.0, stops);
        let dir_x = tilted.end.x - tilted.start.x;
        let dir_y = tilted.end.y - tilted.start.y;
        let len_sq = dir_x * dir_x + dir_y * dir_y;
        let proj =
            |x: f32, y: f32| ((x - tilted.start.x) * dir_x + (y - tilted.start.y) * dir_y) / len_sq;
        assert!((proj(0.0, 1.0) - 0.0).abs() < 1e-5);
        assert!((proj(1.0, 0.0) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn spread_modes_and_perceptual_stop_sampling_behave_as_expected() {
        assert!((SpreadMode::Pad.apply(-0.25) - 0.0).abs() < 1e-6);
        assert!((SpreadMode::Pad.apply(1.5) - 1.0).abs() < 1e-6);

        assert!((SpreadMode::Repeat.apply(1.25) - 0.25).abs() < 1e-6);
        assert!((SpreadMode::Repeat.apply(-0.25) - 0.75).abs() < 1e-6);

        assert!((SpreadMode::Reflect.apply(0.3) - 0.3).abs() < 1e-6);
        assert!((SpreadMode::Reflect.apply(1.3) - 0.7).abs() < 1e-6);
        assert!((SpreadMode::Reflect.apply(-0.3) - 0.3).abs() < 1e-6);

        let blue_yellow = Stops::evenly(&[Color::rgb(0.0, 0.0, 1.0), Color::rgb(1.0, 1.0, 0.0)]);
        let srgb_mid = linear_premultiplied_to_srgb(blue_yellow.linear_premultiplied_at_in(
            0.5,
            SpreadMode::Pad,
            ColorSpace::Srgb,
        ));
        let oklch_mid = linear_premultiplied_to_srgb(blue_yellow.linear_premultiplied_at_in(
            0.5,
            SpreadMode::Pad,
            ColorSpace::Oklch,
        ));
        assert!(oklch_mid.g > srgb_mid.g + 0.2);

        let repeated = linear_premultiplied_to_srgb(blue_yellow.linear_premultiplied_at_in(
            1.25,
            SpreadMode::Repeat,
            ColorSpace::Srgb,
        ));
        let direct = linear_premultiplied_to_srgb(blue_yellow.linear_premultiplied_at_in(
            0.25,
            SpreadMode::Pad,
            ColorSpace::Srgb,
        ));
        assert!((repeated.r - direct.r).abs() < 1e-5 && (repeated.b - direct.b).abs() < 1e-5);
    }
}

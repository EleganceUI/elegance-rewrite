//! Vector paths: building, SVG parsing, flattening, hit testing and stroking.

mod query;
mod stroke;
mod svg;

pub use query::{FillRule, Polyline};
pub use stroke::{LineCap, LineJoin, StrokeStyle};

use crate::Point;
use elg_core::clamped_cast;

/// One drawing step of a [`Path`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    /// Starts a new subpath.
    Move(Point),
    /// A straight line to the point.
    Line(Point),
    /// A quadratic curve: control point, then end point.
    Quad(Point, Point),
    /// A cubic curve: two control points, then end point.
    Cubic(Point, Point, Point),
    /// Closes the subpath with a line back to its start.
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verb {
    Move,
    Line,
    Quad,
    Cubic,
    Close,
}

/// A sequence of lines and curves. Every subpath begins with a move.
///
/// Drawing without a current subpath, or after a close, begins one at the current point.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Path {
    pub(crate) verbs: Vec<Verb>,
    pub(crate) points: Vec<Point>,
    start: Point,
    current: Point,
    open: bool,
}

const KAPPA: f32 = 0.552_284_8;

impl Path {
    /// An empty path.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether nothing has been added.
    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    /// The current point: where the next line or curve starts.
    pub fn current_point(&self) -> Point {
        self.current
    }

    /// The steps of the path, in order.
    pub fn segments(&self) -> impl Iterator<Item = Segment> + '_ {
        let mut points = self.points.iter().copied();
        self.verbs.iter().map(move |verb| match verb {
            Verb::Move => Segment::Move(points.next().unwrap_or_default()),
            Verb::Line => Segment::Line(points.next().unwrap_or_default()),
            Verb::Quad => Segment::Quad(
                points.next().unwrap_or_default(),
                points.next().unwrap_or_default(),
            ),
            Verb::Cubic => Segment::Cubic(
                points.next().unwrap_or_default(),
                points.next().unwrap_or_default(),
                points.next().unwrap_or_default(),
            ),
            Verb::Close => Segment::Close,
        })
    }

    /// Starts a new subpath at `to`.
    pub fn move_to(&mut self, to: Point) -> &mut Self {
        self.verbs.push(Verb::Move);
        self.points.push(to);
        self.start = to;
        self.current = to;
        self.open = true;
        self
    }

    fn ensure_open(&mut self) {
        if !self.open {
            self.move_to(self.current);
        }
    }

    /// Draws a straight line to `to`.
    pub fn line_to(&mut self, to: Point) -> &mut Self {
        self.ensure_open();
        self.verbs.push(Verb::Line);
        self.points.push(to);
        self.current = to;
        self
    }

    /// Draws a quadratic curve to `to`, bent toward `control`.
    pub fn quad_to(&mut self, control: Point, to: Point) -> &mut Self {
        self.ensure_open();
        self.verbs.push(Verb::Quad);
        self.points.extend([control, to]);
        self.current = to;
        self
    }

    /// Draws a cubic curve to `to`, bent toward the two control points.
    pub fn cubic_to(&mut self, control1: Point, control2: Point, to: Point) -> &mut Self {
        self.ensure_open();
        self.verbs.push(Verb::Cubic);
        self.points.extend([control1, control2, to]);
        self.current = to;
        self
    }

    /// Closes the open subpath. The current point returns to the subpath's start. Does nothing
    /// when no subpath is open.
    pub fn close(&mut self) -> &mut Self {
        if self.open {
            self.verbs.push(Verb::Close);
            self.current = self.start;
            self.open = false;
        }
        self
    }

    /// Draws an elliptical arc to `to`, as an SVG `A` command does: radii, the x-axis rotation in
    /// degrees, and the large-arc and sweep flags choose which of the four arcs is meant.
    ///
    /// A zero radius draws a line. An arc to the current point draws nothing. Radii that are too
    /// small are scaled up until the arc fits.
    pub fn arc_to(
        &mut self,
        rx: f32,
        ry: f32,
        rotation_degrees: f32,
        large_arc: bool,
        sweep: bool,
        to: Point,
    ) -> &mut Self {
        let from = self.current;
        if !from.x.is_finite() || !from.y.is_finite() || !to.x.is_finite() || !to.y.is_finite() {
            return self;
        }
        if from == to {
            return self;
        }
        if !rx.is_finite() || !ry.is_finite() || !rotation_degrees.is_finite() {
            return self.line_to(to);
        }
        let (mut rx, mut ry) = (f64::from(rx).abs(), f64::from(ry).abs());
        if rx == 0.0 || ry == 0.0 {
            return self.line_to(to);
        }
        let (sin, cos) = f64::from(rotation_degrees).to_radians().sin_cos();
        let (dx, dy) = (
            (f64::from(from.x) - f64::from(to.x)) / 2.0,
            (f64::from(from.y) - f64::from(to.y)) / 2.0,
        );
        let x1 = cos * dx + sin * dy;
        let y1 = -sin * dx + cos * dy;
        let (ux1, uy1) = (x1 / rx, y1 / ry);
        let lambda = ux1 * ux1 + uy1 * uy1;
        if !lambda.is_finite() || lambda <= 0.0 {
            return self.line_to(to);
        }
        if lambda > 1.0 {
            let scale = lambda.sqrt();
            rx *= scale;
            ry *= scale;
        }
        let (ux1, uy1) = (x1 / rx, y1 / ry);
        let s = ux1 * ux1 + uy1 * uy1;
        if !s.is_finite() || s <= 0.0 {
            return self.line_to(to);
        }
        let mut factor = ((1.0 - s) / s).max(0.0).sqrt();
        if large_arc == sweep {
            factor = -factor;
        }
        let cx1 = factor * (rx * uy1);
        let cy1 = -factor * (ry * ux1);
        let center_x = cos * cx1 - sin * cy1 + (f64::from(from.x) + f64::from(to.x)) / 2.0;
        let center_y = sin * cx1 + cos * cy1 + (f64::from(from.y) + f64::from(to.y)) / 2.0;
        let (ux, uy) = ((x1 - cx1) / rx, (y1 - cy1) / ry);
        let (vx, vy) = ((-x1 - cx1) / rx, (-y1 - cy1) / ry);
        let theta = uy.atan2(ux);
        let mut delta = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
        let tau = std::f64::consts::TAU;
        if !sweep && delta > 0.0 {
            delta -= tau;
        } else if sweep && delta < 0.0 {
            delta += tau;
        }
        let pieces = clamped_cast(
            (delta.abs() / std::f64::consts::FRAC_PI_2 - 1e-3).ceil(),
            1_i32,
            4,
        );
        let step = delta / f64::from(pieces);
        let handle = 4.0 / 3.0 * (step / 4.0).tan();
        let on_arc = |t: f64| {
            let (s, c) = t.sin_cos();
            let (x, y) = (rx * c, ry * s);
            (center_x + cos * x - sin * y, center_y + sin * x + cos * y)
        };
        let tangent = |t: f64| {
            let (s, c) = t.sin_cos();
            let (x, y) = (-rx * s, ry * c);
            (cos * x - sin * y, sin * x + cos * y)
        };
        let mut cubics = [(Point::default(), Point::default(), Point::default()); 4];
        for piece in 0..pieces {
            let (t0, t1) = (
                theta + step * f64::from(piece),
                theta + step * f64::from(piece + 1),
            );
            let (a, b) = (on_arc(t0), on_arc(t1));
            let (ta, tb) = (tangent(t0), tangent(t1));
            let c1 = Point::new((a.0 + ta.0 * handle) as f32, (a.1 + ta.1 * handle) as f32);
            let c2 = Point::new((b.0 - tb.0 * handle) as f32, (b.1 - tb.1 * handle) as f32);
            let end = if piece == pieces - 1 {
                to
            } else {
                Point::new(b.0 as f32, b.1 as f32)
            };
            if !c1.x.is_finite()
                || !c1.y.is_finite()
                || !c2.x.is_finite()
                || !c2.y.is_finite()
                || !end.x.is_finite()
                || !end.y.is_finite()
            {
                return self.line_to(to);
            }
            cubics[piece as usize] = (c1, c2, end);
        }
        for &(c1, c2, end) in &cubics[..pieces as usize] {
            self.cubic_to(c1, c2, end);
        }
        self
    }

    /// Adds a closed rectangle, clockwise on screen from its top-left corner.
    pub fn add_rect(&mut self, rect: crate::Rect) -> &mut Self {
        self.move_to(Point::new(rect.min_x(), rect.min_y()))
            .line_to(Point::new(rect.max_x(), rect.min_y()))
            .line_to(Point::new(rect.max_x(), rect.max_y()))
            .line_to(Point::new(rect.min_x(), rect.max_y()))
            .close()
    }

    /// Adds a closed rectangle with rounded corners. The radius is limited to half the shorter
    /// side; a radius of zero or less adds a plain rectangle.
    pub fn add_rounded_rect(&mut self, rect: crate::Rect, radius: f32) -> &mut Self {
        self.add_rounded_rect_radii(
            rect,
            crate::CornerRadii::all(radius),
            crate::CornerStyle::Circular,
        )
    }

    /// Adds a closed rectangle with continuous (G2-smooth squircle) corners.
    pub fn add_continuous_rounded_rect(&mut self, rect: crate::Rect, radius: f32) -> &mut Self {
        self.add_rounded_rect_radii(
            rect,
            crate::CornerRadii::all(radius),
            crate::CornerStyle::Continuous,
        )
    }

    /// Adds a closed rectangle with per-corner radii and the chosen [`CornerStyle`].
    ///
    /// Radii are scaled down proportionally if adjacent corners would exceed an edge's length.
    /// Non-finite or non-positive radii produce sharp corners.
    pub fn add_rounded_rect_radii(
        &mut self,
        rect: crate::Rect,
        radii: crate::CornerRadii,
        style: crate::CornerStyle,
    ) -> &mut Self {
        let valid_rect = rect.x.is_finite()
            && rect.y.is_finite()
            && rect.width.is_finite()
            && rect.height.is_finite()
            && rect.width > 0.0
            && rect.height > 0.0;

        if !valid_rect {
            return self.add_rect(rect);
        }

        let clean = |r: f32| if r.is_finite() { r.max(0.0) } else { 0.0 };
        let (mut tl, mut tr, mut br, mut bl) = (
            clean(radii.top_left),
            clean(radii.top_right),
            clean(radii.bottom_right),
            clean(radii.bottom_left),
        );

        let mut scale = 1.0_f32;
        for (sum, edge) in [
            (tl + tr, rect.width),
            (bl + br, rect.width),
            (tl + bl, rect.height),
            (tr + br, rect.height),
        ] {
            if sum > edge && sum > 0.0 {
                scale = scale.min(edge / sum);
            }
        }
        tl *= scale;
        tr *= scale;
        br *= scale;
        bl *= scale;

        if tl <= 0.0 && tr <= 0.0 && br <= 0.0 && bl <= 0.0 {
            return self.add_rect(rect);
        }

        // Shoulder extension fraction for full G2-continuous smoothing (Apple / Figma squircle).
        const SHOULDER_EXTRA: f64 = 0.528_665;
        const MAX_TRANSITION_RAD: f64 = std::f64::consts::FRAC_PI_6;

        let edge_room = |a: f32, b: f32, edge: f32| -> f64 {
            let sum = f64::from(a) + f64::from(b);
            if sum <= 0.0 {
                1.0
            } else {
                ((f64::from(edge) / sum - 1.0) / SHOULDER_EXTRA).clamp(0.0, 1.0)
            }
        };

        let (t_tl, t_tr, t_br, t_bl) = match style {
            crate::CornerStyle::Circular => (0.0, 0.0, 0.0, 0.0),
            crate::CornerStyle::Continuous => {
                let top = edge_room(tl, tr, rect.width);
                let bottom = edge_room(bl, br, rect.width);
                let left = edge_room(tl, bl, rect.height);
                let right = edge_room(tr, br, rect.height);
                (
                    top.min(left),
                    top.min(right),
                    bottom.min(right),
                    bottom.min(left),
                )
            }
        };

        let shoulder = |r: f32, t: f64| -> f32 {
            if r <= 0.0 {
                0.0
            } else {
                (f64::from(r) * (1.0 + SHOULDER_EXTRA * t)) as f32
            }
        };

        let (p_tl, p_tr, p_br, p_bl) = (
            shoulder(tl, t_tl),
            shoulder(tr, t_tr),
            shoulder(br, t_br),
            shoulder(bl, t_bl),
        );
        let (x0, y0, x1, y1) = (rect.min_x(), rect.min_y(), rect.max_x(), rect.max_y());
        let p = Point::new;

        let emit_corner = |path: &mut Path,
                           vertex: Point,
                           u_dir: (f64, f64),
                           w_dir: (f64, f64),
                           radius: f32,
                           t: f64| {
            if radius <= 0.0 {
                return;
            }
            let pt = |u: f64, w: f64| {
                Point::new(
                    (f64::from(vertex.x) + u * u_dir.0 + w * w_dir.0) as f32,
                    (f64::from(vertex.y) + u * u_dir.1 + w * w_dir.1) as f32,
                )
            };
            let r = f64::from(radius);
            if t <= 1e-4 {
                let k = r * (1.0 - f64::from(KAPPA));
                path.cubic_to(pt(k, 0.0), pt(0.0, k), pt(0.0, r));
                return;
            }

            let beta = t * MAX_TRANSITION_RAD;
            let (sin_b, cos_b) = beta.sin_cos();
            let tan_half = (beta * 0.5).tan();
            let u3 = r * (1.0 - sin_b);
            let w3 = r * (1.0 - cos_b);
            let c = r * tan_half;
            let u2 = u3 + c * cos_b;
            let b = 1.5 * c * c / (r * sin_b);
            let u1 = u2 + b;
            let extent = r * (1.0 + SHOULDER_EXTRA * t);

            // Entry transition: curvature ramps smoothly from 0 on the straight edge to 1/r.
            path.cubic_to(pt(u1, 0.0), pt(u2, 0.0), pt(u3, w3));

            // Central circular arc spanning (90 deg - 2 * beta).
            let arc_angle = std::f64::consts::FRAC_PI_2 - 2.0 * beta;
            let h = (4.0 / 3.0) * r * (arc_angle * 0.25).tan();
            path.cubic_to(
                pt(u3 - h * cos_b, w3 + h * sin_b),
                pt(w3 + h * sin_b, u3 - h * cos_b),
                pt(w3, u3),
            );

            // Symmetric exit transition: curvature ramps from 1/r back to 0 on the next edge.
            path.cubic_to(pt(0.0, u2), pt(0.0, u1), pt(0.0, extent));
        };

        self.move_to(p(x0 + p_tl, y0)).line_to(p(x1 - p_tr, y0));
        emit_corner(self, p(x1, y0), (-1.0, 0.0), (0.0, 1.0), tr, t_tr);

        self.line_to(p(x1, y1 - p_br));
        emit_corner(self, p(x1, y1), (0.0, -1.0), (-1.0, 0.0), br, t_br);

        self.line_to(p(x0 + p_bl, y1));
        emit_corner(self, p(x0, y1), (1.0, 0.0), (0.0, -1.0), bl, t_bl);

        self.line_to(p(x0, y0 + p_tl));
        emit_corner(self, p(x0, y0), (0.0, 1.0), (1.0, 0.0), tl, t_tl);

        self.close()
    }

    /// Adds a closed ellipse that fills `rect`, clockwise on screen from its rightmost point.
    pub fn add_ellipse(&mut self, rect: crate::Rect) -> &mut Self {
        let (c, rx, ry) = (rect.center(), rect.width / 2.0, rect.height / 2.0);
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        let p = Point::new;
        self.move_to(p(c.x + rx, c.y))
            .cubic_to(
                p(c.x + rx, c.y + ky),
                p(c.x + kx, c.y + ry),
                p(c.x, c.y + ry),
            )
            .cubic_to(
                p(c.x - kx, c.y + ry),
                p(c.x - rx, c.y + ky),
                p(c.x - rx, c.y),
            )
            .cubic_to(
                p(c.x - rx, c.y - ky),
                p(c.x - kx, c.y - ry),
                p(c.x, c.y - ry),
            )
            .cubic_to(
                p(c.x + kx, c.y - ry),
                p(c.x + rx, c.y - ky),
                p(c.x + rx, c.y),
            )
            .close()
    }

    /// Adds a closed circle.
    pub fn add_circle(&mut self, center: Point, radius: f32) -> &mut Self {
        self.add_ellipse(crate::Rect::new(
            center.x - radius,
            center.y - radius,
            2.0 * radius,
            2.0 * radius,
        ))
    }

    /// Appends the subpaths of `other`. The current point and open state become `other`'s, and
    /// no move joins the two. Appending an empty path changes nothing.
    ///
    /// To append a path to itself, append a clone.
    pub fn add_path(&mut self, other: &Path) -> &mut Self {
        if other.is_empty() {
            return self;
        }
        self.verbs.extend_from_slice(&other.verbs);
        self.points.extend_from_slice(&other.points);
        self.start = other.start;
        self.current = other.current;
        self.open = other.open;
        self
    }

    /// A copy scaled by `(sx, sy)` and then moved by `(dx, dy)`. A negative scale mirrors the
    /// path and reverses its winding.
    pub fn transformed(&self, sx: f32, sy: f32, dx: f32, dy: f32) -> Path {
        self.transform(crate::Transform2D::from_matrix(sx, 0.0, 0.0, sy, dx, dy))
    }

    /// A copy with every control point mapped through `transform`.
    pub fn transform(&self, transform: crate::Transform2D) -> Path {
        Path {
            verbs: self.verbs.clone(),
            points: self
                .points
                .iter()
                .map(|&p| transform.apply_point(p))
                .collect(),
            start: transform.apply_point(self.start),
            current: transform.apply_point(self.current),
            open: self.open,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rect;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn near(a: Point, b: Point) -> bool {
        (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3
    }

    #[test]
    fn drawing_after_a_close_starts_at_the_subpath_start() {
        let mut path = Path::new();
        path.move_to(p(1.0, 1.0))
            .line_to(p(5.0, 1.0))
            .close()
            .line_to(p(2.0, 2.0));
        let segments: Vec<_> = path.segments().collect();
        assert_eq!(
            segments,
            [
                Segment::Move(p(1.0, 1.0)),
                Segment::Line(p(5.0, 1.0)),
                Segment::Close,
                Segment::Move(p(1.0, 1.0)),
                Segment::Line(p(2.0, 2.0)),
            ]
        );
    }

    #[test]
    fn close_does_nothing_without_an_open_subpath() {
        let mut path = Path::new();
        path.close();
        assert!(path.is_empty());
    }

    #[test]
    fn a_half_circle_arc_ends_exactly_at_its_end_point() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0))
            .arc_to(5.0, 5.0, 0.0, false, true, p(10.0, 0.0));
        assert_eq!(path.current_point(), p(10.0, 0.0));
        let mut cubics = 0;
        for segment in path.segments() {
            if let Segment::Cubic(c1, c2, end) = segment {
                cubics += 1;
                // Every control point stays near the circle of radius 5 around (5, 0).
                assert!(near(end, end) && c1.y.abs() <= 5.5 + 1e-3 && c2.y.abs() <= 5.5 + 1e-3);
            }
        }
        assert_eq!(cubics, 2);
    }

    #[test]
    fn arcs_with_a_zero_radius_are_lines_and_arcs_to_the_same_point_are_nothing() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0))
            .arc_to(0.0, 3.0, 0.0, false, false, p(4.0, 4.0));
        assert_eq!(path.segments().last(), Some(Segment::Line(p(4.0, 4.0))));
        let before = path.clone();
        path.arc_to(3.0, 3.0, 0.0, false, false, p(4.0, 4.0));
        assert_eq!(path, before);
    }

    #[test]
    fn arc_with_nan_radius_terminates() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0))
            .arc_to(f32::NAN, 1.0, 0.0, true, true, p(1.0, 1.0))
            .arc_to(1e12, 1e12, 0.0, false, true, p(10.0, 1.0));
        assert!(!path.is_empty());
        assert!(
            path.points
                .iter()
                .all(|pt| pt.x.is_finite() && pt.y.is_finite())
        );
    }

    #[test]
    fn shapes_are_closed_and_clockwise() {
        let mut path = Path::new();
        path.add_rect(Rect::new(0.0, 0.0, 2.0, 1.0));
        let segments: Vec<_> = path.segments().collect();
        assert_eq!(segments[1], Segment::Line(p(2.0, 0.0)));
        assert_eq!(segments[4], Segment::Close);
        let mut rounded = Path::new();
        rounded.add_rounded_rect(Rect::new(0.0, 0.0, 10.0, 4.0), 100.0);
        assert!(
            matches!(rounded.segments().nth(1), Some(Segment::Line(l)) if near(l, p(8.0, 0.0)))
        );
        let mut plain = Path::new();
        plain.add_rounded_rect(Rect::new(0.0, 0.0, 2.0, 1.0), 0.0);
        assert_eq!(plain.verbs.len(), 5);
    }

    #[test]
    fn rounded_rects_with_odd_sizes_do_not_panic() {
        for rect in [
            Rect::new(0.0, 0.0, -4.0, 10.0),
            Rect::new(0.0, 0.0, f32::NAN, f32::NAN),
            Rect::new(0.0, 0.0, 0.0, 0.0),
        ] {
            for radius in [2.0, -1.0, f32::NAN, f32::INFINITY] {
                let mut path = Path::new();
                path.add_rounded_rect(rect, radius);
                assert!(!path.is_empty());
            }
        }
    }

    #[test]
    fn appending_an_empty_path_changes_nothing_and_appending_adopts_its_state() {
        let mut path = Path::new();
        path.move_to(p(1.0, 1.0)).line_to(p(2.0, 2.0));
        let before = path.clone();
        path.add_path(&Path::new());
        assert_eq!(path, before);
        let mut other = Path::new();
        other.add_rect(Rect::new(5.0, 5.0, 1.0, 1.0));
        path.add_path(&other);
        assert_eq!(path.current_point(), p(5.0, 5.0));
        assert_eq!(path.verbs.len(), before.verbs.len() + other.verbs.len());
        let copy = path.clone();
        path.add_path(&copy);
        assert_eq!(path.verbs.len(), copy.verbs.len() * 2);
    }

    #[test]
    fn transformed_scales_then_moves_everything() {
        let mut path = Path::new();
        path.move_to(p(1.0, 2.0)).line_to(p(3.0, 4.0));
        let moved = path.transformed(2.0, -1.0, 10.0, 0.0);
        assert_eq!(moved.current_point(), p(16.0, -4.0));
        assert_eq!(moved.segments().next(), Some(Segment::Move(p(12.0, -2.0))));
    }

    #[test]
    fn transform_applies_full_2d_affine_matrix_to_paths() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0)).line_to(p(0.0, 10.0));
        let skewed = path.transform(crate::Transform2D::skew(45.0, 0.0).translated(2.0, 3.0));
        let end = skewed.current_point();
        assert!(near(end, p(12.0, 13.0)));
    }

    #[test]
    fn continuous_rounded_rect_has_g2_entry_and_differs_from_circular() {
        let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
        let radius = 20.0;

        let mut circular = Path::new();
        circular.add_rounded_rect(rect, radius);

        let mut continuous = Path::new();
        continuous.add_continuous_rounded_rect(rect, radius);

        // Continuous corners emit 3 cubics per corner (12 total) vs 1 per corner (4 total).
        let circ_cubics = circular
            .segments()
            .filter(|s| matches!(s, Segment::Cubic(..)))
            .count();
        let cont_cubics = continuous
            .segments()
            .filter(|s| matches!(s, Segment::Cubic(..)))
            .count();
        assert_eq!(circ_cubics, 4);
        assert_eq!(cont_cubics, 12);

        // First corner starts at shoulder extent ~1.528665 * r from the right edge on y = 0.
        let segs: Vec<_> = continuous.segments().collect();
        let Segment::Line(top_end) = segs[1] else {
            panic!("expected top edge line");
        };
        let expected_shoulder = 100.0 - 20.0 * 1.528_665;
        assert!((top_end.x - expected_shoulder).abs() < 0.01);
        assert!((top_end.y - 0.0).abs() < 1e-4);

        // Entry cubic has P0, P1, P2 collinear on y = 0 -> exact zero curvature at edge join.
        let Segment::Cubic(c1, c2, join) = segs[2] else {
            panic!("expected entry cubic");
        };
        assert!(c1.y.abs() < 1e-4 && c2.y.abs() < 1e-4);
        assert!(top_end.x < c1.x && c1.x < c2.x && c2.x < join.x);
        assert!(join.y > 0.0);

        // At x = 80 (where circular corner still has y = 0), continuous corner is already curving
        // smoothly inward, so (80.0, 0.1) is outside continuous but inside circular.
        let probe = p(80.0, 0.1);
        assert!(circular.contains(probe, FillRule::NonZero));
        assert!(!continuous.contains(probe, FillRule::NonZero));

        // Center and interior are strictly inside; bounds match the rectangle.
        assert!(continuous.contains(p(50.0, 50.0), FillRule::NonZero));
        assert!(!continuous.contains(p(1.0, 1.0), FillRule::NonZero));
        let bounds = continuous.bounds();
        assert!(near(p(bounds.x, bounds.y), p(0.0, 0.0)));
        assert!(near(p(bounds.max_x(), bounds.max_y()), p(100.0, 100.0)));
    }

    #[test]
    fn continuous_rounded_rect_clamps_smoothly_for_capsules_asymmetric_radii_and_bad_inputs() {
        // Capsule / circle radius (r = min(w,h)/2) degenerates cleanly with no overlap.
        let mut circle = Path::new();
        circle.add_continuous_rounded_rect(Rect::new(0.0, 0.0, 40.0, 40.0), 20.0);
        let bounds = circle.bounds();
        assert!(near(p(bounds.width, bounds.height), p(40.0, 40.0)));
        assert!(circle.contains(p(20.0, 20.0), FillRule::NonZero));

        // Asymmetric radii: top corners continuous, bottom corners sharp.
        let mut top_only = Path::new();
        top_only.add_rounded_rect_radii(
            Rect::new(0.0, 0.0, 100.0, 60.0),
            crate::CornerRadii {
                top_left: 16.0,
                top_right: 16.0,
                bottom_right: 0.0,
                bottom_left: 0.0,
            },
            crate::CornerStyle::Continuous,
        );
        assert!(top_only.contains(p(1.0, 59.0), FillRule::NonZero));
        assert!(!top_only.contains(p(1.0, 1.0), FillRule::NonZero));

        // NaN / negative / infinite inputs never panic and produce finite points.
        for radius in [-5.0, 0.0, f32::NAN, f32::INFINITY, 1000.0] {
            let mut path = Path::new();
            path.add_continuous_rounded_rect(Rect::new(0.0, 0.0, 50.0, 30.0), radius);
            assert!(
                path.points
                    .iter()
                    .all(|pt| pt.x.is_finite() && pt.y.is_finite())
            );
        }
    }
}

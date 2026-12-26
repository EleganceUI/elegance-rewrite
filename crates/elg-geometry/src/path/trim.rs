//! Arc-length measurement and trimming for vector paths.

use super::{Path, Segment};
use crate::Point;

/// Fixed sample count per quadratic or cubic Bezier segment for arc-length parameterization.
const CURVE_SAMPLES: usize = 32;

/// A single drawable piece of a path with its starting point and accumulated arc length.
#[derive(Clone, Copy)]
enum Piece {
    Line(Point, Point),
    Quad(Point, Point, Point),
    Cubic(Point, Point, Point, Point),
}

fn lerp(a: Point, b: Point, t: f32) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn dist(a: Point, b: Point) -> f64 {
    (f64::from(b.x) - f64::from(a.x)).hypot(f64::from(b.y) - f64::from(a.y))
}

fn eval_quad(p0: Point, p1: Point, p2: Point, t: f32) -> Point {
    let u = 1.0 - t;
    Point::new(
        u * u * p0.x + 2.0 * u * t * p1.x + t * t * p2.x,
        u * u * p0.y + 2.0 * u * t * p1.y + t * t * p2.y,
    )
}

fn eval_cubic(p0: Point, p1: Point, p2: Point, p3: Point, t: f32) -> Point {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    Point::new(
        a * p0.x + b * p1.x + c * p2.x + d * p3.x,
        a * p0.y + b * p1.y + c * p2.y + d * p3.y,
    )
}

fn split_quad_left(p0: Point, p1: Point, p2: Point, t: f32) -> (Point, Point, Point) {
    let q0 = lerp(p0, p1, t);
    let q1 = lerp(p1, p2, t);
    let r = lerp(q0, q1, t);
    (p0, q0, r)
}

fn split_quad_right(p0: Point, p1: Point, p2: Point, t: f32) -> (Point, Point, Point) {
    let q0 = lerp(p0, p1, t);
    let q1 = lerp(p1, p2, t);
    let r = lerp(q0, q1, t);
    (r, q1, p2)
}

fn sub_quad(p0: Point, p1: Point, p2: Point, t0: f32, t1: f32) -> (Point, Point, Point) {
    if t1 <= 0.0 {
        return (p0, p0, p0);
    }
    let (a0, a1, a2) = split_quad_left(p0, p1, p2, t1);
    if t0 <= 0.0 {
        return (a0, a1, a2);
    }
    split_quad_right(a0, a1, a2, (t0 / t1).clamp(0.0, 1.0))
}

fn split_cubic_left(
    p0: Point,
    p1: Point,
    p2: Point,
    p3: Point,
    t: f32,
) -> (Point, Point, Point, Point) {
    let q0 = lerp(p0, p1, t);
    let q1 = lerp(p1, p2, t);
    let q2 = lerp(p2, p3, t);
    let r0 = lerp(q0, q1, t);
    let r1 = lerp(q1, q2, t);
    let s = lerp(r0, r1, t);
    (p0, q0, r0, s)
}

fn split_cubic_right(
    p0: Point,
    p1: Point,
    p2: Point,
    p3: Point,
    t: f32,
) -> (Point, Point, Point, Point) {
    let q0 = lerp(p0, p1, t);
    let q1 = lerp(p1, p2, t);
    let q2 = lerp(p2, p3, t);
    let r0 = lerp(q0, q1, t);
    let r1 = lerp(q1, q2, t);
    let s = lerp(r0, r1, t);
    (s, r1, q2, p3)
}

fn sub_cubic(
    p0: Point,
    p1: Point,
    p2: Point,
    p3: Point,
    t0: f32,
    t1: f32,
) -> (Point, Point, Point, Point) {
    if t1 <= 0.0 {
        return (p0, p0, p0, p0);
    }
    let (a0, a1, a2, a3) = split_cubic_left(p0, p1, p2, p3, t1);
    if t0 <= 0.0 {
        return (a0, a1, a2, a3);
    }
    split_cubic_right(a0, a1, a2, a3, (t0 / t1).clamp(0.0, 1.0))
}

fn point_finite(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// Cumulative chord-length table for a curved piece, with `CURVE_SAMPLES + 1` entries.
fn curve_table(piece: Piece) -> [f64; CURVE_SAMPLES + 1] {
    let mut table = [0.0_f64; CURVE_SAMPLES + 1];
    let mut prev = match piece {
        Piece::Line(p0, _) | Piece::Quad(p0, _, _) | Piece::Cubic(p0, _, _, _) => p0,
    };
    let mut sum = 0.0;
    for (i, slot) in table.iter_mut().enumerate().skip(1) {
        let t = i as f32 / CURVE_SAMPLES as f32;
        let pt = match piece {
            Piece::Line(p0, p1) => lerp(p0, p1, t),
            Piece::Quad(p0, p1, p2) => eval_quad(p0, p1, p2, t),
            Piece::Cubic(p0, p1, p2, p3) => eval_cubic(p0, p1, p2, p3, t),
        };
        let step = dist(prev, pt);
        if step.is_finite() {
            sum += step;
        }
        *slot = sum;
        prev = pt;
    }
    table
}

/// Maps a target arc-length distance along a curve to its Bezier parameter `t` in `0.0..=1.0`.
fn t_at_distance(table: &[f64; CURVE_SAMPLES + 1], target: f64) -> f32 {
    let total = table[CURVE_SAMPLES];
    if total <= 0.0 || target <= 0.0 {
        return 0.0;
    }
    if target >= total {
        return 1.0;
    }
    let idx = table
        .partition_point(|&s| s < target)
        .clamp(1, CURVE_SAMPLES);
    let s0 = table[idx - 1];
    let s1 = table[idx];
    let frac = if s1 > s0 {
        (target - s0) / (s1 - s0)
    } else {
        0.0
    };
    (((idx - 1) as f64 + frac) / CURVE_SAMPLES as f64) as f32
}

struct MeasuredPiece {
    piece: Piece,
    length: f64,
    table: Option<[f64; CURVE_SAMPLES + 1]>,
    /// True when this piece starts a fresh subpath disconnected from the previous piece.
    starts_subpath: bool,
}

fn measure_pieces(path: &Path) -> (Vec<MeasuredPiece>, f64) {
    let mut pieces = Vec::new();
    let mut total = 0.0_f64;
    let mut subpath_start = Point::default();
    let mut current = Point::default();
    let mut has_subpath = false;
    let mut next_starts_subpath = true;

    for segment in path.segments() {
        match segment {
            Segment::Move(to) => {
                subpath_start = to;
                current = to;
                has_subpath = point_finite(to);
                next_starts_subpath = true;
            }
            Segment::Line(to) => {
                if has_subpath && point_finite(current) && point_finite(to) {
                    let length = dist(current, to);
                    if length > 0.0 && length.is_finite() {
                        pieces.push(MeasuredPiece {
                            piece: Piece::Line(current, to),
                            length,
                            table: None,
                            starts_subpath: next_starts_subpath,
                        });
                        total += length;
                        next_starts_subpath = false;
                    }
                }
                current = to;
            }
            Segment::Quad(c, to) => {
                if has_subpath && point_finite(current) && point_finite(c) && point_finite(to) {
                    let piece = Piece::Quad(current, c, to);
                    let table = curve_table(piece);
                    let length = table[CURVE_SAMPLES];
                    if length > 0.0 && length.is_finite() {
                        pieces.push(MeasuredPiece {
                            piece,
                            length,
                            table: Some(table),
                            starts_subpath: next_starts_subpath,
                        });
                        total += length;
                        next_starts_subpath = false;
                    }
                }
                current = to;
            }
            Segment::Cubic(c1, c2, to) => {
                if has_subpath
                    && point_finite(current)
                    && point_finite(c1)
                    && point_finite(c2)
                    && point_finite(to)
                {
                    let piece = Piece::Cubic(current, c1, c2, to);
                    let table = curve_table(piece);
                    let length = table[CURVE_SAMPLES];
                    if length > 0.0 && length.is_finite() {
                        pieces.push(MeasuredPiece {
                            piece,
                            length,
                            table: Some(table),
                            starts_subpath: next_starts_subpath,
                        });
                        total += length;
                        next_starts_subpath = false;
                    }
                }
                current = to;
            }
            Segment::Close => {
                if has_subpath && point_finite(current) && point_finite(subpath_start) {
                    let length = dist(current, subpath_start);
                    if length > 0.0 && length.is_finite() {
                        pieces.push(MeasuredPiece {
                            piece: Piece::Line(current, subpath_start),
                            length,
                            table: None,
                            starts_subpath: next_starts_subpath,
                        });
                        total += length;
                    }
                }
                current = subpath_start;
                next_starts_subpath = true;
            }
        }
    }

    (pieces, total)
}

impl Path {
    /// The approximate total arc length of all segments in this path.
    pub fn length(&self) -> f32 {
        let (_, total) = measure_pieces(self);
        total as f32
    }

    /// Returns the sub-path spanning normalized arc-length fractions `from` to `to`.
    ///
    /// Both `from` and `to` are clamped to `0.0..=1.0`. Returns an empty path when `from >= to` or
    /// either bound is NaN, and returns an exact clone when `from <= 0.0` and `to >= 1.0`.
    /// Trimming preserves exact quadratic and cubic Bezier curves by subdividing only boundary
    /// segments.
    pub fn trimmed(&self, from: f32, to: f32) -> Path {
        if self.is_empty() || from.is_nan() || to.is_nan() {
            return Path::new();
        }
        let from = from.clamp(0.0, 1.0);
        let to = to.clamp(0.0, 1.0);
        if from >= to {
            return Path::new();
        }
        if from <= 0.0 && to >= 1.0 {
            return self.clone();
        }

        let (pieces, total) = measure_pieces(self);
        if !(total > 0.0 && total.is_finite()) {
            return Path::new();
        }

        let start_dist = f64::from(from) * total;
        let end_dist = f64::from(to) * total;
        let mut out = Path::new();
        let mut cursor = 0.0_f64;
        let mut pen_down = false;

        for measured in &pieces {
            let piece_start = cursor;
            let piece_end = cursor + measured.length;
            cursor = piece_end;

            if measured.starts_subpath {
                pen_down = false;
            }
            if piece_end <= start_dist || piece_start >= end_dist {
                pen_down = false;
                continue;
            }

            let clip_start = (start_dist - piece_start).max(0.0);
            let clip_end = (end_dist - piece_start).min(measured.length);
            if clip_end <= clip_start {
                continue;
            }

            let whole = clip_start <= 0.0 && clip_end >= measured.length;
            match measured.piece {
                Piece::Line(p0, p1) => {
                    let (a, b) = if whole {
                        (p0, p1)
                    } else {
                        let t0 = (clip_start / measured.length) as f32;
                        let t1 = (clip_end / measured.length) as f32;
                        (lerp(p0, p1, t0), lerp(p0, p1, t1))
                    };
                    if !pen_down {
                        out.move_to(a);
                    }
                    out.line_to(b);
                }
                Piece::Quad(p0, p1, p2) => {
                    let (a, c, b) = if whole {
                        (p0, p1, p2)
                    } else {
                        let table = measured.table.as_ref().expect("quad has length table");
                        let t0 = t_at_distance(table, clip_start);
                        let t1 = t_at_distance(table, clip_end);
                        sub_quad(p0, p1, p2, t0, t1)
                    };
                    if !pen_down {
                        out.move_to(a);
                    }
                    out.quad_to(c, b);
                }
                Piece::Cubic(p0, p1, p2, p3) => {
                    let (a, c1, c2, b) = if whole {
                        (p0, p1, p2, p3)
                    } else {
                        let table = measured.table.as_ref().expect("cubic has length table");
                        let t0 = t_at_distance(table, clip_start);
                        let t1 = t_at_distance(table, clip_end);
                        sub_cubic(p0, p1, p2, p3, t0, t1)
                    };
                    if !pen_down {
                        out.move_to(a);
                    }
                    out.cubic_to(c1, c2, b);
                }
            }
            pen_down = clip_end >= measured.length;
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rect;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn near(a: Point, b: Point, eps: f32) -> bool {
        (a.x - b.x).abs() < eps && (a.y - b.y).abs() < eps
    }

    #[test]
    fn trimming_a_straight_line_slices_by_arc_length_fraction() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0)).line_to(p(100.0, 0.0));

        let trimmed = path.trimmed(0.2, 0.7);
        let segments: Vec<_> = trimmed.segments().collect();

        assert_eq!(segments.len(), 2);
        assert!(matches!(segments[0], Segment::Move(pt) if near(pt, p(20.0, 0.0), 1e-4)));
        assert!(matches!(segments[1], Segment::Line(pt) if near(pt, p(70.0, 0.0), 1e-4)));
        assert!((trimmed.length() - 50.0).abs() < 1e-3);
    }

    #[test]
    fn trimming_a_closed_rectangle_spans_edges_including_the_closing_edge() {
        let mut rect = Path::new();
        rect.add_rect(Rect::new(0.0, 0.0, 10.0, 10.0));

        assert!((rect.length() - 40.0).abs() < 1e-3);

        // Last quarter is the closing edge from (0, 10) back to (0, 0).
        let last = rect.trimmed(0.75, 1.0);
        let segments: Vec<_> = last.segments().collect();

        assert_eq!(segments.len(), 2);
        assert!(matches!(segments[0], Segment::Move(pt) if near(pt, p(0.0, 10.0), 1e-4)));
        assert!(matches!(segments[1], Segment::Line(pt) if near(pt, p(0.0, 0.0), 1e-4)));

        // Halfway through top edge to halfway down right edge: (5,0) -> (10,0) -> (10,5).
        let corner = rect.trimmed(0.125, 0.375);
        let segments: Vec<_> = corner.segments().collect();

        assert_eq!(segments.len(), 3);
        assert!(matches!(segments[0], Segment::Move(pt) if near(pt, p(5.0, 0.0), 1e-4)));
        assert!(matches!(segments[1], Segment::Line(pt) if near(pt, p(10.0, 0.0), 1e-4)));
        assert!(matches!(segments[2], Segment::Line(pt) if near(pt, p(10.0, 5.0), 1e-4)));
    }

    #[test]
    fn trimming_a_circle_preserves_cubic_curves_and_accurate_arc_endpoints() {
        let mut circle = Path::new();
        circle.add_circle(p(0.0, 0.0), 50.0);

        let expected_circumference = std::f32::consts::TAU * 50.0;
        assert!((circle.length() - expected_circumference).abs() < 0.2);

        // First quarter starts at (50, 0) and ends at (0, 50) (clockwise, y-down).
        let quarter = circle.trimmed(0.0, 0.25);
        let segments: Vec<_> = quarter.segments().collect();

        assert!(segments.iter().any(|s| matches!(s, Segment::Cubic(..))));
        assert!(matches!(segments[0], Segment::Move(pt) if near(pt, p(50.0, 0.0), 0.1)));
        assert!(near(quarter.current_point(), p(0.0, 50.0), 0.1));
        assert!((quarter.length() - expected_circumference * 0.25).abs() < 0.2);

        // Half-way arc from 0.25 to 0.75 runs from (0, 50) through (-50, 0) to (0, -50).
        let half = circle.trimmed(0.25, 0.75);
        assert!(matches!(
            half.segments().next(),
            Some(Segment::Move(pt)) if near(pt, p(0.0, 50.0), 0.1)
        ));
        assert!(near(half.current_point(), p(0.0, -50.0), 0.1));
    }

    #[test]
    fn trimming_a_quadratic_curve_stays_on_the_curve() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0))
            .quad_to(p(50.0, 100.0), p(100.0, 0.0));

        let trimmed = path.trimmed(0.25, 0.75);
        let segments: Vec<_> = trimmed.segments().collect();

        assert!(matches!(segments[0], Segment::Move(_)));
        assert!(matches!(segments[1], Segment::Quad(_, _)));
        assert!((trimmed.length() - path.length() * 0.5).abs() < 0.5);
    }

    #[test]
    fn trimming_handles_full_empty_reversed_clamped_and_nan_ranges() {
        let mut rect = Path::new();
        rect.add_rect(Rect::new(0.0, 0.0, 10.0, 10.0));

        assert_eq!(rect.trimmed(0.0, 1.0), rect);
        assert_eq!(rect.trimmed(-0.5, 1.5), rect);
        assert!(rect.trimmed(0.5, 0.5).is_empty());
        assert!(rect.trimmed(0.8, 0.2).is_empty());
        assert!(rect.trimmed(f32::NAN, 0.5).is_empty());
        assert!(rect.trimmed(0.0, f32::NAN).is_empty());
        assert!(Path::new().trimmed(0.0, 0.5).is_empty());
    }

    #[test]
    fn trimming_across_multiple_subpaths_starts_each_subpath_with_a_move() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0))
            .line_to(p(10.0, 0.0))
            .move_to(p(0.0, 20.0))
            .line_to(p(10.0, 20.0));

        let trimmed = path.trimmed(0.25, 0.75);
        let segments: Vec<_> = trimmed.segments().collect();

        assert_eq!(segments.len(), 4);
        assert!(matches!(segments[0], Segment::Move(pt) if near(pt, p(5.0, 0.0), 1e-4)));
        assert!(matches!(segments[1], Segment::Line(pt) if near(pt, p(10.0, 0.0), 1e-4)));
        assert!(matches!(segments[2], Segment::Move(pt) if near(pt, p(0.0, 20.0), 1e-4)));
        assert!(matches!(segments[3], Segment::Line(pt) if near(pt, p(5.0, 20.0), 1e-4)));
    }
}

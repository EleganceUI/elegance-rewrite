//! Basic geometry types. Units are points; y grows downward.

/// A size in whole pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

/// A position.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    /// A point at `(x, y)`.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// A width and a height.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    /// A size of `width` by `height`.
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// An axis-aligned rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    /// A rectangle with its top-left corner at `(x, y)`.
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// The left edge.
    pub fn min_x(&self) -> f32 {
        self.x
    }

    /// The top edge.
    pub fn min_y(&self) -> f32 {
        self.y
    }

    /// The right edge.
    pub fn max_x(&self) -> f32 {
        self.x + self.width
    }

    /// The bottom edge.
    pub fn max_y(&self) -> f32 {
        self.y + self.height
    }

    /// The middle of the rectangle.
    pub fn center(&self) -> Point {
        Point::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    /// The width and height.
    pub fn size(&self) -> Size {
        Size::new(self.width, self.height)
    }

    /// Whether the rectangle covers no area.
    pub fn is_empty(&self) -> bool {
        !(self.x.is_finite() && self.y.is_finite() && self.width > 0.0 && self.height > 0.0)
    }

    /// The area, 0 for an empty rectangle.
    pub fn area(&self) -> f32 {
        if self.is_empty() {
            0.0
        } else {
            self.width * self.height
        }
    }

    /// The smallest rectangle holding both. An empty rectangle contributes nothing.
    pub fn union(&self, other: Rect) -> Rect {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return *self;
        }
        let (x0, y0) = (
            self.min_x().min(other.min_x()),
            self.min_y().min(other.min_y()),
        );
        let (x1, y1) = (
            self.max_x().max(other.max_x()),
            self.max_y().max(other.max_y()),
        );
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// The area both cover, or an empty rectangle when they do not overlap.
    pub fn intersection(&self, other: Rect) -> Rect {
        if self.is_empty() || other.is_empty() {
            return Rect::default();
        }
        let (x0, y0) = (
            self.min_x().max(other.min_x()),
            self.min_y().max(other.min_y()),
        );
        let (x1, y1) = (
            self.max_x().min(other.max_x()),
            self.max_y().min(other.max_y()),
        );
        if x1 > x0 && y1 > y0 {
            Rect::new(x0, y0, x1 - x0, y1 - y0)
        } else {
            Rect::default()
        }
    }

    /// Whether the two overlap by some area.
    pub fn intersects(&self, other: Rect) -> bool {
        !self.intersection(other).is_empty()
    }

    /// Grows every edge outward by `amount`; a negative amount shrinks, stopping at empty.
    pub fn outset(&self, amount: f32) -> Rect {
        let amount = if amount.is_nan() { 0.0 } else { amount };
        Rect::new(
            self.x - amount,
            self.y - amount,
            (self.width + 2.0 * amount).max(0.0),
            (self.height + 2.0 * amount).max(0.0),
        )
    }

    /// Moves the rectangle.
    pub fn translated(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.width, self.height)
    }

    /// Moves every edge in by `amount`. The origin always moves; a size that would go negative
    /// stops at zero.
    pub fn inset(&self, amount: f32) -> Rect {
        let amount = if amount.is_nan() { 0.0 } else { amount };
        Rect::new(
            self.x + amount,
            self.y + amount,
            (self.width - 2.0 * amount).max(0.0),
            (self.height - 2.0 * amount).max(0.0),
        )
    }
}

/// The radius of each corner of a rounded rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CornerRadii {
    /// Top-left radius.
    pub top_left: f32,
    /// Top-right radius.
    pub top_right: f32,
    /// Bottom-right radius.
    pub bottom_right: f32,
    /// Bottom-left radius.
    pub bottom_left: f32,
}

impl CornerRadii {
    /// The same radius on every corner.
    pub const fn all(radius: f32) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }
}

/// How the corners of a rounded rectangle curve into its straight edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CornerStyle {
    /// Quarter-circle arcs meeting the straight edges with tangent (G1) continuity.
    #[default]
    Circular,
    /// Smooth superellipse-inspired curves (squircles) meeting the straight edges with
    /// curvature (G2) continuity.
    Continuous,
}

/// The thickness of a border or rule: a fixed number of logical points, or a single physical
/// device pixel (`Hairline`) that resolves to `1.0 / scale` at the display's scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BorderWidth {
    /// A thickness in logical points.
    Points(f32),
    /// Exactly one physical pixel at the active display scale factor (`1.0 / scale`).
    Hairline,
}

impl Default for BorderWidth {
    fn default() -> Self {
        Self::Points(1.0)
    }
}

impl BorderWidth {
    /// A 1-physical-pixel hairline border width.
    pub const HAIRLINE: Self = Self::Hairline;

    /// A border width in logical points.
    pub const fn points(width: f32) -> Self {
        Self::Points(width)
    }

    /// Whether this width is a physical-pixel hairline.
    pub const fn is_hairline(self) -> bool {
        matches!(self, Self::Hairline)
    }

    /// Resolves the width to logical points at `scale` pixels per point.
    pub fn resolve(self, scale: f32) -> f32 {
        match self {
            Self::Points(points) => {
                if points.is_finite() {
                    points.max(0.0)
                } else {
                    0.0
                }
            }
            Self::Hairline => {
                if scale.is_finite() && scale > 0.0 {
                    1.0 / scale
                } else {
                    1.0
                }
            }
        }
    }
}

macro_rules! border_width_from_numbers {
    ($($t:ty),*) => {$(
        impl From<$t> for BorderWidth {
            fn from(value: $t) -> Self {
                Self::Points(value as f32)
            }
        }
    )*};
}

border_width_from_numbers!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);

/// Space on each side. Leading and trailing flip with the layout direction.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeInsets {
    /// Top inset.
    pub top: f32,
    /// Leading inset.
    pub leading: f32,
    /// Bottom inset.
    pub bottom: f32,
    /// Trailing inset.
    pub trailing: f32,
}

impl EdgeInsets {
    /// The same inset on every side.
    pub const fn all(length: f32) -> Self {
        Self {
            top: length,
            leading: length,
            bottom: length,
            trailing: length,
        }
    }

    /// `horizontal` on leading and trailing, `vertical` on top and bottom.
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            top: vertical,
            leading: horizontal,
            bottom: vertical,
            trailing: horizontal,
        }
    }
}

/// A horizontal position within a space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HorizontalAlignment {
    /// The leading edge.
    Leading,
    /// The middle.
    #[default]
    Center,
    /// The trailing edge.
    Trailing,
}

/// A vertical position within a space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalAlignment {
    /// The top edge.
    Top,
    /// The middle.
    #[default]
    Center,
    /// The bottom edge.
    Bottom,
    /// The baseline of the first line of text, falling back to the bottom edge.
    FirstTextBaseline,
    /// The baseline of the last line of text, falling back to the bottom edge.
    LastTextBaseline,
}

/// Where a view sits inside the space it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Alignment {
    /// The horizontal part.
    pub horizontal: HorizontalAlignment,
    /// The vertical part.
    pub vertical: VerticalAlignment,
}

impl Alignment {
    /// Centered both ways.
    pub const CENTER: Self = Self::new(HorizontalAlignment::Center, VerticalAlignment::Center);
    /// Centered along the top.
    pub const TOP: Self = Self::new(HorizontalAlignment::Center, VerticalAlignment::Top);
    /// Centered along the bottom.
    pub const BOTTOM: Self = Self::new(HorizontalAlignment::Center, VerticalAlignment::Bottom);
    /// Centered against the leading edge.
    pub const LEADING: Self = Self::new(HorizontalAlignment::Leading, VerticalAlignment::Center);
    /// Centered against the trailing edge.
    pub const TRAILING: Self = Self::new(HorizontalAlignment::Trailing, VerticalAlignment::Center);
    /// The top-leading corner.
    pub const TOP_LEADING: Self = Self::new(HorizontalAlignment::Leading, VerticalAlignment::Top);
    /// The top-trailing corner.
    pub const TOP_TRAILING: Self = Self::new(HorizontalAlignment::Trailing, VerticalAlignment::Top);
    /// The bottom-leading corner.
    pub const BOTTOM_LEADING: Self =
        Self::new(HorizontalAlignment::Leading, VerticalAlignment::Bottom);
    /// The bottom-trailing corner.
    pub const BOTTOM_TRAILING: Self =
        Self::new(HorizontalAlignment::Trailing, VerticalAlignment::Bottom);

    /// An alignment from its two parts.
    pub const fn new(horizontal: HorizontalAlignment, vertical: VerticalAlignment) -> Self {
        Self {
            horizontal,
            vertical,
        }
    }
}

/// A layout direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// Left to right.
    Horizontal,
    /// Top to bottom.
    Vertical,
}

/// A set of sides of a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges(u8);

impl Edges {
    /// No sides.
    pub const NONE: Self = Self(0);
    /// The top side.
    pub const TOP: Self = Self(1);
    /// The leading side.
    pub const LEADING: Self = Self(2);
    /// The bottom side.
    pub const BOTTOM: Self = Self(4);
    /// The trailing side.
    pub const TRAILING: Self = Self(8);
    /// Leading and trailing.
    pub const HORIZONTAL: Self = Self(2 | 8);
    /// Top and bottom.
    pub const VERTICAL: Self = Self(1 | 4);
    /// Every side.
    pub const ALL: Self = Self(15);

    /// Whether the two sets share any side.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

impl std::ops::BitOr for Edges {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// The size a parent offers a child. A missing side means the child picks its own.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProposedSize {
    /// The offered width, if any.
    pub width: Option<f32>,
    /// The offered height, if any.
    pub height: Option<f32>,
}

impl From<Size> for ProposedSize {
    /// Offers exactly this size.
    fn from(size: Size) -> Self {
        Self {
            width: Some(size.width),
            height: Some(size.height),
        }
    }
}

impl ProposedSize {
    /// Nothing offered: the child takes its ideal size.
    pub const fn unspecified() -> Self {
        Self {
            width: None,
            height: None,
        }
    }

    /// Zero offered on both sides: the child takes its minimum size.
    pub const fn zero() -> Self {
        Self {
            width: Some(0.0),
            height: Some(0.0),
        }
    }

    /// An unbounded offer: the child takes its maximum size.
    pub const fn infinite() -> Self {
        Self {
            width: Some(f32::INFINITY),
            height: Some(f32::INFINITY),
        }
    }

    /// The offer with each missing side taken from `fallback`.
    pub fn replacing_unspecified(&self, fallback: Size) -> Size {
        Size::new(
            self.width.unwrap_or(fallback.width),
            self.height.unwrap_or(fallback.height),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inset_always_moves_the_origin_and_clamps_the_size() {
        let rect = Rect::new(0.0, 0.0, 10.0, 4.0).inset(3.0);
        assert_eq!(rect, Rect::new(3.0, 3.0, 4.0, 0.0));
    }

    #[test]
    fn union_intersection_and_outset() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 10.0, 10.0);
        assert_eq!(a.union(b), Rect::new(0.0, 0.0, 15.0, 15.0));
        assert_eq!(a.intersection(b), Rect::new(5.0, 5.0, 5.0, 5.0));
        assert!(
            a.intersects(b) && !a.intersects(Rect::new(10.0, 0.0, 5.0, 5.0)),
            "touching edges do not overlap"
        );
        assert_eq!(a.union(Rect::default()), a);
        assert_eq!(a.outset(1.0), Rect::new(-1.0, -1.0, 12.0, 12.0));
        assert_eq!(a.translated(2.0, -1.0).area(), 100.0);
        assert!(Rect::new(0.0, 0.0, f32::NAN, 5.0).is_empty());
        assert!(Rect::new(f32::NAN, 0.0, 10.0, 10.0).is_empty());
        assert_eq!(
            a.intersection(Rect::new(0.0, 0.0, f32::NAN, f32::NAN)),
            Rect::default()
        );
        assert!(!a.intersects(Rect::new(0.0, 0.0, f32::NAN, f32::NAN)));
        assert_eq!(a.outset(-20.0), Rect::new(20.0, 20.0, 0.0, 0.0));
        assert_eq!(a.outset(f32::NAN), a);
        assert_eq!(a.inset(f32::NAN), a);
    }

    #[test]
    fn rect_edges_and_center() {
        let rect = Rect::new(1.0, 2.0, 4.0, 6.0);
        assert_eq!((rect.max_x(), rect.max_y()), (5.0, 8.0));
        assert_eq!(rect.center(), Point::new(3.0, 5.0));
    }

    #[test]
    fn edge_sets_overlap_when_they_share_a_side() {
        assert!(Edges::HORIZONTAL.contains(Edges::LEADING));
        assert!(!Edges::HORIZONTAL.contains(Edges::TOP));
        assert!((Edges::TOP | Edges::LEADING).contains(Edges::HORIZONTAL));
        assert_eq!(Edges::HORIZONTAL | Edges::VERTICAL, Edges::ALL);
    }

    #[test]
    fn proposed_sizes_fill_in_the_missing_sides() {
        let proposal = ProposedSize {
            width: Some(5.0),
            height: None,
        };
        let size = proposal.replacing_unspecified(Size::new(9.0, 7.0));
        assert_eq!((size.width, size.height), (5.0, 7.0));
    }

    #[test]
    fn insets_and_alignment_defaults() {
        assert_eq!(
            EdgeInsets::symmetric(1.0, 2.0),
            EdgeInsets {
                top: 2.0,
                leading: 1.0,
                bottom: 2.0,
                trailing: 1.0
            }
        );
        assert_eq!(Alignment::default(), Alignment::CENTER);
    }

    #[test]
    fn border_width_resolves_points_and_physical_pixel_hairlines() {
        assert_eq!(BorderWidth::from(2).resolve(1.0), 2.0);
        assert_eq!(BorderWidth::from(2.5_f32).resolve(2.0), 2.5);
        assert_eq!(BorderWidth::Points(-1.0).resolve(2.0), 0.0);
        assert_eq!(BorderWidth::Points(f32::NAN).resolve(2.0), 0.0);

        for scale in [1.0_f32, 1.5, 2.0, 3.0] {
            let resolved = BorderWidth::Hairline.resolve(scale);
            assert!((resolved * scale - 1.0).abs() < 1e-6, "scale {scale}");
        }
        assert_eq!(BorderWidth::Hairline.resolve(0.0), 1.0);
        assert_eq!(BorderWidth::Hairline.resolve(f32::NAN), 1.0);
        assert!(BorderWidth::HAIRLINE.is_hairline());
        assert!(!BorderWidth::points(1.0).is_hairline());
    }
}

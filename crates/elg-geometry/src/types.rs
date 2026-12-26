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

/// The horizontal reading and layout direction of a user interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LayoutDirection {
    /// Leading is left and trailing is right.
    #[default]
    LeftToRight,
    /// Leading is right and trailing is left.
    RightToLeft,
}

impl LayoutDirection {
    /// Whether this direction is right-to-left.
    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::RightToLeft)
    }
}

/// Physical safe-area insets of a window in logical points (for notches, rounded corners,
/// title bars, or system overlays).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SafeAreaInsets {
    /// Inset from the top edge.
    pub top: f32,
    /// Inset from the bottom edge.
    pub bottom: f32,
    /// Inset from the physical left edge.
    pub left: f32,
    /// Inset from the physical right edge.
    pub right: f32,
}

impl SafeAreaInsets {
    /// Zero insets on every edge.
    pub const ZERO: Self = Self {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    };

    /// Safe-area insets from physical edges `(top, left, bottom, right)`.
    pub const fn new(top: f32, left: f32, bottom: f32, right: f32) -> Self {
        Self {
            top,
            bottom,
            left,
            right,
        }
    }

    /// Whether every inset is zero (or non-positive after sanitization).
    pub fn is_zero(self) -> bool {
        let s = self.sanitized();

        s.top == 0.0 && s.bottom == 0.0 && s.left == 0.0 && s.right == 0.0
    }

    /// Clamps non-finite and negative insets to zero.
    pub fn sanitized(self) -> Self {
        let clean = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };

        Self {
            top: clean(self.top),
            bottom: clean(self.bottom),
            left: clean(self.left),
            right: clean(self.right),
        }
    }

    /// Converts these physical insets into directional [`EdgeInsets`] for `direction`.
    pub fn to_edge_insets(self, direction: LayoutDirection) -> EdgeInsets {
        let s = self.sanitized();

        match direction {
            LayoutDirection::LeftToRight => EdgeInsets {
                top: s.top,
                leading: s.left,
                bottom: s.bottom,
                trailing: s.right,
            },
            LayoutDirection::RightToLeft => EdgeInsets {
                top: s.top,
                leading: s.right,
                bottom: s.bottom,
                trailing: s.left,
            },
        }
    }

    /// Keeps only the insets corresponding to `edges` in `direction`, zeroing the rest.
    pub fn masked(self, edges: Edges, direction: LayoutDirection) -> Self {
        let s = self.sanitized();
        let (left_edge, right_edge) = match direction {
            LayoutDirection::LeftToRight => (Edges::LEADING, Edges::TRAILING),
            LayoutDirection::RightToLeft => (Edges::TRAILING, Edges::LEADING),
        };

        Self {
            top: if edges.contains(Edges::TOP) {
                s.top
            } else {
                0.0
            },
            bottom: if edges.contains(Edges::BOTTOM) {
                s.bottom
            } else {
                0.0
            },
            left: if edges.contains(left_edge) {
                s.left
            } else {
                0.0
            },
            right: if edges.contains(right_edge) {
                s.right
            } else {
                0.0
            },
        }
    }

    /// Zeroes out the insets corresponding to `edges` in `direction`, keeping the rest.
    pub fn ignoring(self, edges: Edges, direction: LayoutDirection) -> Self {
        let s = self.sanitized();
        let (left_edge, right_edge) = match direction {
            LayoutDirection::LeftToRight => (Edges::LEADING, Edges::TRAILING),
            LayoutDirection::RightToLeft => (Edges::TRAILING, Edges::LEADING),
        };

        Self {
            top: if edges.contains(Edges::TOP) {
                0.0
            } else {
                s.top
            },
            bottom: if edges.contains(Edges::BOTTOM) {
                0.0
            } else {
                s.bottom
            },
            left: if edges.contains(left_edge) {
                0.0
            } else {
                s.left
            },
            right: if edges.contains(right_edge) {
                0.0
            } else {
                s.right
            },
        }
    }
}

impl From<SafeAreaInsets> for EdgeInsets {
    fn from(insets: SafeAreaInsets) -> Self {
        insets.to_edge_insets(LayoutDirection::LeftToRight)
    }
}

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

    /// The physical left inset for `direction`.
    pub const fn left(self, direction: LayoutDirection) -> f32 {
        match direction {
            LayoutDirection::LeftToRight => self.leading,
            LayoutDirection::RightToLeft => self.trailing,
        }
    }

    /// The physical right inset for `direction`.
    pub const fn right(self, direction: LayoutDirection) -> f32 {
        match direction {
            LayoutDirection::LeftToRight => self.trailing,
            LayoutDirection::RightToLeft => self.leading,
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

impl HorizontalAlignment {
    /// Fraction across the horizontal axis (0.0 is physical left, 1.0 is physical right) in
    /// `direction`.
    pub const fn fraction_in(self, direction: LayoutDirection) -> f32 {
        match (self, direction) {
            (Self::Leading, LayoutDirection::LeftToRight)
            | (Self::Trailing, LayoutDirection::RightToLeft) => 0.0,
            (Self::Center, _) => 0.5,
            (Self::Trailing, LayoutDirection::LeftToRight)
            | (Self::Leading, LayoutDirection::RightToLeft) => 1.0,
        }
    }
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
    fn layout_direction_flips_leading_and_trailing_for_insets_and_alignment() {
        let insets = EdgeInsets {
            top: 4.0,
            leading: 10.0,
            bottom: 8.0,
            trailing: 20.0,
        };

        assert_eq!(insets.left(LayoutDirection::LeftToRight), 10.0);
        assert_eq!(insets.right(LayoutDirection::LeftToRight), 20.0);
        assert_eq!(insets.left(LayoutDirection::RightToLeft), 20.0);
        assert_eq!(insets.right(LayoutDirection::RightToLeft), 10.0);

        assert_eq!(
            HorizontalAlignment::Leading.fraction_in(LayoutDirection::LeftToRight),
            0.0
        );
        assert_eq!(
            HorizontalAlignment::Trailing.fraction_in(LayoutDirection::LeftToRight),
            1.0
        );
        assert_eq!(
            HorizontalAlignment::Leading.fraction_in(LayoutDirection::RightToLeft),
            1.0
        );
        assert_eq!(
            HorizontalAlignment::Trailing.fraction_in(LayoutDirection::RightToLeft),
            0.0
        );
        assert_eq!(
            HorizontalAlignment::Center.fraction_in(LayoutDirection::RightToLeft),
            0.5
        );
    }

    #[test]
    fn safe_area_insets_sanitize_mask_ignore_and_convert_with_direction() {
        let raw = SafeAreaInsets::new(44.0, 12.0, -5.0, f32::NAN);
        let clean = raw.sanitized();

        assert_eq!(clean, SafeAreaInsets::new(44.0, 12.0, 0.0, 0.0));
        assert!(!clean.is_zero());
        assert!(SafeAreaInsets::ZERO.is_zero());

        let physical = SafeAreaInsets::new(20.0, 8.0, 16.0, 24.0);

        assert_eq!(
            physical.to_edge_insets(LayoutDirection::LeftToRight),
            EdgeInsets {
                top: 20.0,
                leading: 8.0,
                bottom: 16.0,
                trailing: 24.0,
            }
        );
        assert_eq!(
            physical.to_edge_insets(LayoutDirection::RightToLeft),
            EdgeInsets {
                top: 20.0,
                leading: 24.0,
                bottom: 16.0,
                trailing: 8.0,
            }
        );
        assert_eq!(
            physical.masked(Edges::LEADING, LayoutDirection::RightToLeft),
            SafeAreaInsets::new(0.0, 0.0, 0.0, 24.0)
        );
        assert_eq!(
            physical.ignoring(Edges::TOP | Edges::LEADING, LayoutDirection::LeftToRight),
            SafeAreaInsets::new(0.0, 0.0, 16.0, 24.0)
        );
    }
}

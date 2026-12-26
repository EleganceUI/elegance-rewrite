//! Shapes, which fill what they are offered, and where they are hit.

use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::paint::{DisplayList, is_clear};
use crate::layout::Layout;
use crate::styles::theme::ForegroundKey;
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::{Animated, Animation, Interpolate};
use elg_geometry::{
    CornerRadii, FillRule, LineCap, LineJoin, Path, Point, Polyline, ProposedSize, Rect, Size,
    StrokeAlignment, StrokeStyle,
};
use elg_paint::{Color, ShapeStyle};
use elg_render::display::{Command, PathCommand, RectCommand};
use std::rc::Rc;
use std::sync::Arc;

/// What a shape reports when nothing is proposed.
const DEFAULT_IDEAL_SIZE: Size = Size::new(10.0, 10.0);

/// How finely outlines are cut into straight lines to tell what is inside: a quarter point.
const FLATTEN_TOLERANCE: f32 = 0.25;

/// The order in which a shape's fill and stroke are painted, matching CSS `paint-order`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokePaintOrder {
    /// Draw the fill first, then the stroke on top (the default).
    #[default]
    AboveFill,
    /// Draw the stroke first, then the fill on top so thick strokes never encroach on the fill.
    BelowFill,
}

/// Extra stroke settings passed by name in `elg!`:
/// `Circle().stroke(.accent, 4, alignment: .outside, paint_order: .below_fill, cap: .round)`.
#[derive(Clone, Default)]
pub struct StrokeOptions {
    pub cap: Option<LineCap>,
    pub join: Option<LineJoin>,
    pub miter_limit: Option<f32>,
    pub dash: Option<Vec<f32>>,
    pub dash_phase: Option<Prop<f32>>,
    pub alignment: Option<StrokeAlignment>,
    pub paint_order: Option<StrokePaintOrder>,
    pub double: Option<bool>,
}

#[crate::dot_helpers]
impl StrokeOptions {
    pub fn cap(mut self, cap: impl Into<LineCap>) -> Self {
        self.cap = Some(cap.into());

        self
    }

    pub fn join(mut self, join: impl Into<LineJoin>) -> Self {
        self.join = Some(join.into());

        self
    }

    pub fn miter_limit(mut self, limit: impl Number) -> Self {
        self.miter_limit = Some(limit.to_f32());

        self
    }

    pub fn dash(mut self, pattern: impl Into<Vec<f32>>) -> Self {
        self.dash = Some(pattern.into());

        self
    }

    pub fn dash_phase(mut self, phase: impl IntoProp<f32>) -> Self {
        self.dash_phase = Some(phase.into_prop());

        self
    }

    pub fn alignment(mut self, alignment: impl Into<StrokeAlignment>) -> Self {
        self.alignment = Some(alignment.into());

        self
    }

    pub fn paint_order(mut self, order: impl Into<StrokePaintOrder>) -> Self {
        self.paint_order = Some(order.into());

        self
    }

    pub fn double(mut self, double: bool) -> Self {
        self.double = Some(double);

        self
    }
}

/// Where the outline of a path shape comes from.
pub(crate) struct ShapePath {
    path: Path,
    view_box: Option<Rect>,
    builder: Option<Box<dyn Fn(Rect) -> Path>>,
    rule: FillRule,
}

/// What a shape is the outline of.
#[derive(Clone)]
pub(crate) enum ShapeKind {
    Rectangle,
    RoundedRectangle(CornerRadii),
    Capsule,
    Circle,
    Path(Rc<ShapePath>),
}

/// A path is the same only as itself.
impl PartialEq for ShapeKind {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Rectangle, Self::Rectangle)
            | (Self::Capsule, Self::Capsule)
            | (Self::Circle, Self::Circle) => true,
            (Self::RoundedRectangle(one), Self::RoundedRectangle(other)) => one == other,
            (Self::Path(one), Self::Path(other)) => Rc::ptr_eq(one, other),
            _ => false,
        }
    }
}

/// A line along the edge of a shape.
#[derive(Clone, PartialEq)]
pub(crate) struct ShapeStroke {
    paint: Prop<ShapeStyle>,
    width: Prop<f32>,
    dash_phase: Prop<f32>,
    alignment: StrokeAlignment,
    paint_order: StrokePaintOrder,
    style: StrokeStyle,
}

impl ShapeStroke {
    fn static_eq(&self, other: &Self) -> bool {
        self.alignment == other.alignment
            && self.paint_order == other.paint_order
            && self.style.cap == other.style.cap
            && self.style.join == other.style.join
            && self.style.miter_limit == other.style.miter_limit
            && self.style.dash == other.style.dash
            && self.style.double == other.style.double
    }
}

/// Arc-length fraction range of a shape's outline to keep.
#[derive(Clone, PartialEq)]
struct ShapeTrim {
    from: Prop<f32>,
    to: Prop<f32>,
}

/// Options of a shape made of a path.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PathShapeOptions {
    /// The path's own coordinate box, as in SVG: the path is scaled to fit the frame, keeping its
    /// aspect ratio, and centred. Without it, coordinates are points from the frame's corner. A box
    /// with no width or height counts as none.
    pub view_box: Option<Rect>,
    /// Which points the outline encloses.
    pub fill_rule: FillRule,
}

/// A shape that fills the frame it is given: the whole proposal, and 10 points in a dimension the
/// proposal leaves open. It is an immutable description: filling or stroking it makes another.
#[derive(Clone, PartialEq)]
pub struct Shape {
    kind: ShapeKind,
    fill: Option<Prop<ShapeStyle>>,
    stroke: Option<ShapeStroke>,
    trim: Option<ShapeTrim>,
    /// Concentric expansion outside the frame, in points (used by view outlines).
    outset: Option<Prop<f32>>,
}

#[crate::dot_helpers]
impl Shape {
    fn of(kind: ShapeKind) -> Self {
        Self {
            kind,
            fill: None,
            stroke: None,
            trim: None,
            outset: None,
        }
    }

    pub fn rectangle() -> Self {
        Self::of(ShapeKind::Rectangle)
    }

    /// A rectangle with the same rounding on every corner, at most half its shorter side.
    pub fn rounded_rectangle(radius: f32) -> Self {
        Self::rounded_rectangle_radii(CornerRadii::all(radius))
    }

    /// A rectangle with a radius for each corner, each at most half its shorter side.
    pub fn rounded_rectangle_radii(radii: CornerRadii) -> Self {
        Self::of(ShapeKind::RoundedRectangle(radii))
    }

    /// A rectangle with fully rounded ends along its shorter side.
    pub fn capsule() -> Self {
        Self::of(ShapeKind::Capsule)
    }

    /// The largest circle that fits, centred.
    pub fn circle() -> Self {
        Self::of(ShapeKind::Circle)
    }

    /// A vector path. Every subpath counts as closed for filling.
    pub fn path(path: Path, options: PathShapeOptions) -> Self {
        Self::of(ShapeKind::Path(Rc::new(ShapePath {
            path,
            view_box: options.view_box,
            builder: None,
            rule: options.fill_rule,
        })))
    }

    /// A shape whose path depends on its frame, made again for each size. `path` is given the
    /// frame as a rectangle at the origin and returns the path in points from the frame's corner.
    pub fn custom(path: impl Fn(Rect) -> Path + 'static, fill_rule: FillRule) -> Self {
        Self::of(ShapeKind::Path(Rc::new(ShapePath {
            path: Path::new(),
            view_box: None,
            builder: Some(Box::new(path)),
            rule: fill_rule,
        })))
    }

    /// Fills the shape, instead of any fill before. A shape with neither fill nor stroke takes the
    /// foreground; one with a stroke is not filled unless asked to be.
    pub fn fill(mut self, style: impl IntoProp<ShapeStyle>) -> Self {
        self.fill = Some(style.into_prop());

        self
    }

    /// Keeps only the arc-length fraction from `from` to `to` (each in `0.0..=1.0`) of the
    /// shape's outline. Both bounds may be reactive and animated.
    pub fn trim(mut self, from: impl IntoProp<f32>, to: impl IntoProp<f32>) -> Self {
        self.trim = Some(ShapeTrim {
            from: from.into_prop(),
            to: to.into_prop(),
        });

        self
    }

    /// A line of `width` points along the edge, half of it outside.
    pub fn stroke(mut self, paint: impl IntoProp<ShapeStyle>, width: impl IntoProp<f32>) -> Self {
        let width_prop = width.into_prop();
        let initial_width = width_prop.static_value().copied().unwrap_or(1.0);
        let style = StrokeStyle::solid(initial_width);

        self.stroke = Some(ShapeStroke {
            paint: paint.into_prop(),
            width: width_prop,
            dash_phase: Prop::Value(0.0),
            alignment: StrokeAlignment::Center,
            paint_order: StrokePaintOrder::AboveFill,
            style,
        });

        self
    }

    /// A line of `width` points configured with `options`:
    /// `Circle().stroke(.accent, 4, alignment: .outside, paint_order: .below_fill)` in `elg!`.
    pub fn stroke_with(
        self,
        paint: impl IntoProp<ShapeStyle>,
        width: impl IntoProp<f32>,
        options: impl FnOnce(StrokeOptions) -> StrokeOptions,
    ) -> Self {
        let options = options(StrokeOptions::default());
        let width_prop = width.into_prop();
        let initial_width = width_prop.static_value().copied().unwrap_or(1.0);
        let mut style = StrokeStyle::solid(initial_width);

        if let Some(cap) = options.cap {
            style.cap = cap;
        }
        if let Some(join) = options.join {
            style.join = join;
        }
        if let Some(limit) = options.miter_limit {
            style.miter_limit = limit;
        }
        if let Some(dash) = options.dash {
            style.dash = dash;
        }
        if let Some(double) = options.double {
            style.double = double;
        }

        let alignment = options.alignment.unwrap_or(style.alignment);
        style.alignment = alignment;

        let dash_phase = options
            .dash_phase
            .unwrap_or_else(|| Prop::Value(style.dash_phase));
        let paint_order = options.paint_order.unwrap_or(StrokePaintOrder::AboveFill);

        let mut shape = self;
        shape.stroke = Some(ShapeStroke {
            paint: paint.into_prop(),
            width: width_prop,
            dash_phase,
            alignment,
            paint_order,
            style,
        });

        shape
    }

    /// A line with caps, joins, dashes, and alignment given by `style`.
    pub fn stroke_styled(mut self, paint: impl IntoProp<ShapeStyle>, style: StrokeStyle) -> Self {
        let width = Prop::Value(style.width);
        let dash_phase = Prop::Value(style.dash_phase);
        let alignment = style.alignment;

        self.stroke = Some(ShapeStroke {
            paint: paint.into_prop(),
            width,
            dash_phase,
            alignment,
            paint_order: StrokePaintOrder::AboveFill,
            style,
        });

        self
    }

    /// A line of `width` points inside the edge.
    pub fn stroke_border(
        mut self,
        paint: impl IntoProp<ShapeStyle>,
        width: impl IntoProp<f32>,
    ) -> Self {
        let width_prop = width.into_prop();
        let initial_width = width_prop.static_value().copied().unwrap_or(1.0);
        let style = StrokeStyle::solid(initial_width).alignment(StrokeAlignment::Inside);

        self.stroke = Some(ShapeStroke {
            paint: paint.into_prop(),
            width: width_prop,
            dash_phase: Prop::Value(0.0),
            alignment: StrokeAlignment::Inside,
            paint_order: StrokePaintOrder::AboveFill,
            style,
        });

        self
    }

    /// A styled line inside the edge, keeping caps, joins, dashes, and double settings from
    /// `style`.
    pub fn stroke_border_styled(
        mut self,
        paint: impl IntoProp<ShapeStyle>,
        mut style: StrokeStyle,
    ) -> Self {
        style.alignment = StrokeAlignment::Inside;
        let width = Prop::Value(style.width);
        let dash_phase = Prop::Value(style.dash_phase);

        self.stroke = Some(ShapeStroke {
            paint: paint.into_prop(),
            width,
            dash_phase,
            alignment: StrokeAlignment::Inside,
            paint_order: StrokePaintOrder::AboveFill,
            style,
        });

        self
    }

    /// Sets where the stroke sits relative to the outline (`Inside`, `Center`, or `Outside`).
    pub fn stroke_alignment(mut self, alignment: impl Into<StrokeAlignment>) -> Self {
        let alignment = alignment.into();

        if let Some(stroke) = &mut self.stroke {
            stroke.alignment = alignment;
            stroke.style.alignment = alignment;
        }

        self
    }

    /// Sets a reactive or animated stroke width in points on an existing stroke.
    pub fn stroke_width(mut self, width: impl IntoProp<f32>) -> Self {
        if let Some(stroke) = &mut self.stroke {
            stroke.width = width.into_prop();
        }

        self
    }

    /// Sets a reactive or animated dash phase in points on an existing stroke.
    pub fn dash_phase(mut self, phase: impl IntoProp<f32>) -> Self {
        if let Some(stroke) = &mut self.stroke {
            stroke.dash_phase = phase.into_prop();
        }

        self
    }

    /// Sets whether the stroke paints above or below the shape's fill.
    pub fn paint_order(mut self, order: impl Into<StrokePaintOrder>) -> Self {
        let order = order.into();

        if let Some(stroke) = &mut self.stroke {
            stroke.paint_order = order;
        }

        self
    }

    /// Concentrically expands (or shrinks when negative) the shape's outline by `offset` points.
    pub(crate) fn outset(mut self, offset: impl IntoProp<f32>) -> Self {
        self.outset = Some(offset.into_prop());

        self
    }

    pub(crate) fn kind(&self) -> &ShapeKind {
        &self.kind
    }
}

/// What can be made into a shape: shapes, and the plain ones named by a type.
pub trait IntoShape {
    fn into_shape(self) -> Shape;
}

impl IntoShape for Shape {
    fn into_shape(self) -> Shape {
        self
    }
}

/// A rectangle that fills its frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rectangle;

/// A rectangle with fully rounded ends.
#[derive(Debug, Clone, Copy, Default)]
pub struct Capsule;

/// The largest circle that fits.
#[derive(Debug, Clone, Copy, Default)]
pub struct Circle;

impl IntoShape for Rectangle {
    fn into_shape(self) -> Shape {
        Shape::rectangle()
    }
}

impl IntoShape for Capsule {
    fn into_shape(self) -> Shape {
        Shape::capsule()
    }
}

impl IntoShape for Circle {
    fn into_shape(self) -> Shape {
        Shape::circle()
    }
}

/// Filling, trimming, and stroking, for anything that is a shape.
#[crate::dot_helpers]
pub trait ShapeExt: IntoShape + Sized {
    fn fill(self, style: impl IntoProp<ShapeStyle>) -> Shape {
        self.into_shape().fill(style)
    }

    fn trim(self, from: impl IntoProp<f32>, to: impl IntoProp<f32>) -> Shape {
        self.into_shape().trim(from, to)
    }

    fn stroke(self, paint: impl IntoProp<ShapeStyle>, width: impl IntoProp<f32>) -> Shape {
        self.into_shape().stroke(paint, width)
    }

    fn stroke_with(
        self,
        paint: impl IntoProp<ShapeStyle>,
        width: impl IntoProp<f32>,
        options: impl FnOnce(StrokeOptions) -> StrokeOptions,
    ) -> Shape {
        self.into_shape().stroke_with(paint, width, options)
    }

    fn stroke_styled(self, paint: impl IntoProp<ShapeStyle>, style: StrokeStyle) -> Shape {
        self.into_shape().stroke_styled(paint, style)
    }

    fn stroke_border(self, paint: impl IntoProp<ShapeStyle>, width: impl IntoProp<f32>) -> Shape {
        self.into_shape().stroke_border(paint, width)
    }

    fn stroke_border_styled(self, paint: impl IntoProp<ShapeStyle>, style: StrokeStyle) -> Shape {
        self.into_shape().stroke_border_styled(paint, style)
    }

    fn stroke_alignment(self, alignment: impl Into<StrokeAlignment>) -> Shape {
        self.into_shape().stroke_alignment(alignment)
    }

    fn stroke_width(self, width: impl IntoProp<f32>) -> Shape {
        self.into_shape().stroke_width(width)
    }

    fn dash_phase(self, phase: impl IntoProp<f32>) -> Shape {
        self.into_shape().dash_phase(phase)
    }

    fn paint_order(self, order: impl Into<StrokePaintOrder>) -> Shape {
        self.into_shape().paint_order(order)
    }
}

impl<S: IntoShape> ShapeExt for S {}

impl IntoView for Shape {
    fn into_view(self) -> View {
        View::new(self)
    }
}

macro_rules! shape_view {
    ($($name:ident),*) => {$(
        impl IntoView for $name {
            fn into_view(self) -> View {
                self.into_shape().into_view()
            }
        }
    )*};
}

shape_view!(Rectangle, Capsule, Circle);

/// The rectangle and rounding a shape occupies inside `frame`.
pub(crate) fn shape_outline(kind: &ShapeKind, frame: Rect) -> (Rect, CornerRadii) {
    match kind {
        ShapeKind::Path(_) | ShapeKind::Rectangle => (frame, CornerRadii::default()),
        ShapeKind::RoundedRectangle(radii) => (frame, *radii),
        ShapeKind::Capsule => (frame, CornerRadii::all(frame.width.min(frame.height) / 2.0)),
        ShapeKind::Circle => {
            let d = frame.width.min(frame.height);
            let rect = Rect::new(
                frame.x + (frame.width - d) / 2.0,
                frame.y + (frame.height - d) / 2.0,
                d,
                d,
            );

            (rect, CornerRadii::all(d / 2.0))
        }
    }
}

/// Concentrically expands `rect` and non-zero `radii` by `delta` (negative `delta` insets).
fn adjust_outline(rect: Rect, radii: CornerRadii, delta: f32) -> (Rect, CornerRadii) {
    if delta == 0.0 || !delta.is_finite() {
        return (rect, radii);
    }

    let raw_max = if rect.width.is_finite() && rect.height.is_finite() {
        (rect.width.min(rect.height) / 2.0).max(0.0)
    } else {
        0.0
    };
    let adjust = |radius: f32| {
        if radius.is_finite() && radius > 0.0 {
            (radius.min(raw_max) + delta).max(0.0)
        } else {
            0.0
        }
    };

    (
        rect.inset(-delta),
        CornerRadii {
            top_left: adjust(radii.top_left),
            top_right: adjust(radii.top_right),
            bottom_right: adjust(radii.bottom_right),
            bottom_left: adjust(radii.bottom_left),
        },
    )
}

/// Whether `point` is inside a rounded rectangle. Each radius is at most half the shorter side, so
/// one that is too large makes the corner as round as it can be.
fn outline_contains(rect: Rect, radii: CornerRadii, point: Point) -> bool {
    if point.x < rect.x || point.y < rect.y || point.x >= rect.max_x() || point.y >= rect.max_y() {
        return false;
    }

    let raw_max = if rect.width.is_finite() && rect.height.is_finite() {
        0.5 * rect.width.min(rect.height)
    } else {
        0.0
    };
    let max_radius = if raw_max.is_finite() {
        raw_max.max(0.0)
    } else {
        0.0
    };
    let centre = rect.center();

    let in_corner = |radius: f32, cx: f32, cy: f32| {
        let radius = if radius.is_finite() {
            radius.clamp(0.0, max_radius)
        } else {
            0.0
        };
        let left = cx < centre.x;
        let top = cy < centre.y;
        let x = if left {
            rect.x + radius
        } else {
            rect.max_x() - radius
        };
        let y = if top {
            rect.y + radius
        } else {
            rect.max_y() - radius
        };
        let beyond_x = if left { point.x < x } else { point.x > x };
        let beyond_y = if top { point.y < y } else { point.y > y };

        if !beyond_x || !beyond_y {
            // Not in this corner's square.
            return true;
        }

        let (dx, dy) = (point.x - x, point.y - y);

        dx * dx + dy * dy <= radius * radius
    };

    in_corner(radii.top_left, rect.x, rect.y)
        && in_corner(radii.top_right, rect.max_x(), rect.y)
        && in_corner(radii.bottom_right, rect.max_x(), rect.max_y())
        && in_corner(radii.bottom_left, rect.x, rect.max_y())
}

/// A rounded rectangle as a path, with a radius per corner. Starts at the top edge and runs
/// clockwise (for a circle, 12 o'clock clockwise).
fn rounded_rect_path(r: Rect, radii: CornerRadii) -> Path {
    const KAPPA: f32 = 0.552_284_8;

    let raw_max = if r.width.is_finite() && r.height.is_finite() {
        r.width.min(r.height) / 2.0
    } else {
        0.0
    };
    let max_radius = if raw_max.is_finite() {
        raw_max.max(0.0)
    } else {
        0.0
    };
    let clamp = |radius: f32| {
        if radius.is_finite() {
            radius.clamp(0.0, max_radius)
        } else {
            0.0
        }
    };
    let (tl, tr, br, bl) = (
        clamp(radii.top_left),
        clamp(radii.top_right),
        clamp(radii.bottom_right),
        clamp(radii.bottom_left),
    );

    let mut path = Path::new();

    path.move_to(Point::new(r.x + tl, r.y))
        .line_to(Point::new(r.max_x() - tr, r.y));

    if tr > 0.0 {
        path.cubic_to(
            Point::new(r.max_x() - tr * (1.0 - KAPPA), r.y),
            Point::new(r.max_x(), r.y + tr * (1.0 - KAPPA)),
            Point::new(r.max_x(), r.y + tr),
        );
    }

    path.line_to(Point::new(r.max_x(), r.max_y() - br));

    if br > 0.0 {
        path.cubic_to(
            Point::new(r.max_x(), r.max_y() - br * (1.0 - KAPPA)),
            Point::new(r.max_x() - br * (1.0 - KAPPA), r.max_y()),
            Point::new(r.max_x() - br, r.max_y()),
        );
    }

    path.line_to(Point::new(r.x + bl, r.max_y()));

    if bl > 0.0 {
        path.cubic_to(
            Point::new(r.x + bl * (1.0 - KAPPA), r.max_y()),
            Point::new(r.x, r.max_y() - bl * (1.0 - KAPPA)),
            Point::new(r.x, r.max_y() - bl),
        );
    }

    path.line_to(Point::new(r.x, r.y + tl));

    if tl > 0.0 {
        path.cubic_to(
            Point::new(r.x, r.y + tl * (1.0 - KAPPA)),
            Point::new(r.x + tl * (1.0 - KAPPA), r.y),
            Point::new(r.x + tl, r.y),
        );
    }

    path.close();

    path
}

type Polygons = Vec<Vec<Point>>;

/// A path cut into polygons. A subpath of fewer than three points encloses nothing.
fn polygons_of(path: &Path) -> Polygons {
    polygons_with(path, FLATTEN_TOLERANCE)
}

fn polygons_with(path: &Path, tolerance: f32) -> Polygons {
    path.flatten(tolerance)
        .into_iter()
        .filter(|line| line.points.len() >= 3)
        .map(|line| line.points)
        .collect()
}

fn polygons_contain(polygons: &Polygons, p: Point, rule: FillRule) -> bool {
    let mut winding = 0_i32;

    for polygon in polygons {
        for (i, &a) in polygon.iter().enumerate() {
            let b = polygon[(i + 1) % polygon.len()];
            let side = (b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y);

            if a.y <= p.y {
                if b.y > p.y && side > 0.0 {
                    winding += 1;
                }
            } else if b.y <= p.y && side < 0.0 {
                winding -= 1;
            }
        }
    }

    match rule {
        FillRule::NonZero => winding != 0,
        FillRule::EvenOdd => winding % 2 != 0,
    }
}

/// The outline of the shape as a path, for a frame `local` at the origin.
fn shape_path(kind: &ShapeKind, local: Rect) -> Path {
    let ShapeKind::Path(source) = kind else {
        let (rect, radii) = shape_outline(kind, local);

        return rounded_rect_path(rect, radii);
    };

    if let Some(builder) = &source.builder {
        return builder(local);
    }

    match source.view_box {
        // The box fits the frame, keeping its aspect ratio, centred.
        Some(box_) if box_.width > 0.0 && box_.height > 0.0 => {
            let k = (local.width / box_.width).min(local.height / box_.height);
            let dx = (local.width - box_.width * k) / 2.0 - box_.x * k;
            let dy = (local.height - box_.height * k) / 2.0 - box_.y * k;

            source.path.transformed(k, k, dx, dy)
        }
        _ => source.path.clone(),
    }
}

/// What a shape remembers of the polygons it was last asked about, for the size of its frame.
#[derive(Default)]
pub(crate) struct AreaCache {
    size: Option<Size>,
    polygons: Rc<Polygons>,
}

impl AreaCache {
    fn polygons(&mut self, size: Size, make: impl FnOnce() -> Polygons) -> Rc<Polygons> {
        if self.size != Some(size) {
            self.polygons = Rc::new(make());
            self.size = Some(size);
        }

        self.polygons.clone()
    }
}

#[derive(Clone, Copy, PartialEq)]
struct StrokeKey {
    size: Size,
    trim: Option<(f32, f32)>,
    width: f32,
    dash_phase: f32,
    outset: f32,
}

#[derive(Default)]
struct StrokeAreaCache {
    key: Option<StrokeKey>,
    polygons: Rc<Polygons>,
}

impl StrokeAreaCache {
    fn polygons(&mut self, key: StrokeKey, make: impl FnOnce() -> Polygons) -> Rc<Polygons> {
        if self.key != Some(key) {
            self.polygons = Rc::new(make());
            self.key = Some(key);
        }

        self.polygons.clone()
    }

    fn clear(&mut self) {
        self.key = None;
    }
}

/// The mask that a path shape makes for its frame, kept for the size and scale it was made for, as
/// the same path is drawn again each frame.
#[derive(Default)]
pub(crate) struct MaskCache {
    key: Option<(Size, f32)>,
    mask: Option<PathCommand>,
}

impl MaskCache {
    /// The mask of `shape` in `frame` for `scale`, made again only when the frame's size or the scale
    /// changed: the flattened polygons are shared, and only where the mask goes is set.
    pub(crate) fn mask(
        &mut self,
        shape: &ShapeKind,
        frame: Rect,
        scale: f32,
    ) -> Option<PathCommand> {
        let key = (frame.size(), scale);

        if self.key != Some(key) {
            self.mask = shape.mask(Rect::new(0.0, 0.0, frame.width, frame.height), scale);
            self.key = Some(key);
        }

        let mut mask = self.mask.clone()?;

        mask.offset = Point::new(frame.x, frame.y);

        Some(mask)
    }
}

impl ShapeKind {
    /// For a path, what covers it in `frame` as a command that masks, flattened for `scale`;
    /// `None` for the rounded rectangles, which clip analytically, and for an empty path.
    pub(crate) fn mask(&self, frame: Rect, scale: f32) -> Option<PathCommand> {
        let ShapeKind::Path(source) = self else {
            return None;
        };

        let local = Rect::new(0.0, 0.0, frame.width, frame.height);
        let tolerance = FLATTEN_TOLERANCE / scale.max(0.25);
        let (polygons, bounds) =
            command_polygons(&polygons_with(&shape_path(self, local), tolerance))?;

        Some(PathCommand {
            polygons,
            bounds,
            paint_bounds: None,
            scale: 1.0,
            offset: Point::new(frame.x, frame.y),
            fill: ShapeStyle::Color(Color::WHITE),
            rule: source.rule,
        })
    }

    /// Whether `point` is inside the shape placed in `frame`: by its outline for the rounded
    /// rectangles, and by its path and fill rule for paths.
    pub(crate) fn contains(&self, point: Point, frame: Rect, cache: &mut AreaCache) -> bool {
        let ShapeKind::Path(source) = self else {
            let (rect, radii) = shape_outline(self, frame);

            return outline_contains(rect, radii, point);
        };

        let local = Rect::new(0.0, 0.0, frame.width, frame.height);
        let polygons = cache.polygons(frame.size(), || polygons_of(&shape_path(self, local)));

        polygons_contain(
            &polygons,
            Point::new(point.x - frame.x, point.y - frame.y),
            source.rule,
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
struct GeometryKey {
    size: Size,
    scale: f32,
    trim: Option<(f32, f32)>,
    stroke_width: f32,
    dash_phase: f32,
    outset: f32,
}

/// What a shape drawn through paths is made of, for a frame size, scale, and animated stroke state.
struct PaintGeometry {
    key: GeometryKey,
    fill: Option<(Arc<Vec<Polyline>>, Rect)>,
    stroke: Option<(Arc<Vec<Polyline>>, Rect, Option<Rect>)>,
}

struct ShapeElement {
    kind: ShapeKind,
    /// Whether the shape was given a fill.
    filled: bool,
    stroke: Option<ShapeStroke>,
    /// What it is filled with, once it has been told.
    fill: Animated<ShapeStyle>,
    fill_set: bool,
    stroke_paint: Animated<ShapeStyle>,
    stroke_paint_set: bool,
    stroke_width: Animated<f32>,
    stroke_width_set: bool,
    dash_phase: Animated<f32>,
    dash_phase_set: bool,
    trimmed: bool,
    trim_from: Animated<f32>,
    trim_from_set: bool,
    trim_to: Animated<f32>,
    trim_to_set: bool,
    has_outset: bool,
    outset: Animated<f32>,
    outset_set: bool,
    fill_area: AreaCache,
    stroke_area: StrokeAreaCache,
    geometry: Option<PaintGeometry>,
}

/// Whether a frame has anything to draw in: a finite size of more than nothing.
fn drawable(frame: Rect) -> bool {
    [frame.x, frame.y, frame.width, frame.height]
        .iter()
        .all(|v| v.is_finite())
        && frame.width > 0.0
        && frame.height > 0.0
}

/// The polygons as a command takes them, and the box that holds them.
fn command_polygons(polygons: &Polygons) -> Option<(Arc<Vec<Polyline>>, Rect)> {
    let mut points = polygons.iter().flatten();
    let first = points.next()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x, first.y);

    for p in points {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }

    let lines = polygons
        .iter()
        .map(|points| Polyline {
            points: points.clone(),
            closed: true,
        })
        .collect();

    Some((Arc::new(lines), Rect::new(x0, y0, x1 - x0, y1 - y0)))
}

/// Builds the stroked polygons of a shape in local coordinates (origin at `(0, 0)`), returning the
/// polygons and an optional gradient anchor box covering the untrimmed shape outline.
fn build_stroke_polygons(
    kind: &ShapeKind,
    local: Rect,
    outset: f32,
    trim: Option<(f32, f32)>,
    style: &StrokeStyle,
    tolerance: f32,
) -> (Polygons, Option<Rect>) {
    if !(style.width > 0.0 && style.width.is_finite()) {
        return (Vec::new(), None);
    }

    let outer_reach = match style.alignment {
        StrokeAlignment::Inside => 0.0,
        StrokeAlignment::Center => style.width * 0.5,
        StrokeAlignment::Outside => style.width,
    };

    if matches!(kind, ShapeKind::Path(_)) {
        let base = shape_path(kind, local);
        let paint_bounds = trim.map(|_| base.bounds().outset(outer_reach));
        let line = match trim {
            Some((from, to)) => base.trimmed(from, to),
            None => base,
        };

        return (
            polygons_with(&line.stroked(style, tolerance), tolerance),
            paint_bounds,
        );
    }

    let (raw_rect, raw_radii) = shape_outline(kind, local);
    let (rect, radii) = adjust_outline(raw_rect, raw_radii, outset);
    if !drawable(rect) {
        return (Vec::new(), None);
    }

    let paint_bounds = adjust_outline(rect, radii, outer_reach).0;
    let stroke_at = |delta: f32, width: f32, out: &mut Polygons| {
        let (mid_rect, mid_radii) = adjust_outline(rect, radii, delta);
        if !drawable(mid_rect) {
            if trim.is_none() && style.alignment == StrokeAlignment::Inside && style.dash.is_empty()
            {
                out.extend(polygons_with(&rounded_rect_path(rect, radii), tolerance));
            }
            return;
        }
        let mut line = rounded_rect_path(mid_rect, mid_radii);
        if let Some((from, to)) = trim {
            line = line.trimmed(from, to);
        }
        let band_style = StrokeStyle {
            width,
            alignment: StrokeAlignment::Center,
            double: false,
            ..style.clone()
        };
        out.extend(polygons_with(
            &line.stroked(&band_style, tolerance),
            tolerance,
        ));
    };

    let mut polygons = Vec::new();
    if style.double {
        let band = style.width / 3.0;
        let half_band = band * 0.5;
        let (delta_outer, delta_inner) = match style.alignment {
            StrokeAlignment::Inside => (-half_band, -(style.width - half_band)),
            StrokeAlignment::Center => (
                style.width * 0.5 - half_band,
                -(style.width * 0.5 - half_band),
            ),
            StrokeAlignment::Outside => (style.width - half_band, half_band),
        };
        stroke_at(delta_outer, band, &mut polygons);
        stroke_at(delta_inner, band, &mut polygons);
    } else {
        let delta = match style.alignment {
            StrokeAlignment::Inside => -style.width * 0.5,
            StrokeAlignment::Center => 0.0,
            StrokeAlignment::Outside => style.width * 0.5,
        };
        stroke_at(delta, style.width, &mut polygons);
    }

    (polygons, Some(paint_bounds))
}

impl ShapeElement {
    fn is_animating(&self) -> bool {
        self.fill.animating()
            || self.stroke_paint.animating()
            || self.stroke_width.animating()
            || self.dash_phase.animating()
            || self.trim_from.animating()
            || self.trim_to.animating()
            || self.outset.animating()
    }

    fn current_outset(&self) -> f32 {
        if self.has_outset {
            let value = self.outset.current();
            if value.is_finite() { value } else { 0.0 }
        } else {
            0.0
        }
    }

    fn current_trim(&self) -> Option<(f32, f32)> {
        if !self.trimmed {
            return None;
        }
        let from = self.trim_from.current();
        let to = self.trim_to.current();
        if from.is_nan() || to.is_nan() {
            return Some((0.0, 0.0));
        }
        let from = from.clamp(0.0, 1.0);
        let to = to.clamp(0.0, 1.0);
        if from <= 0.0 && to >= 1.0 {
            None
        } else {
            Some((from, to))
        }
    }

    fn effective_stroke_style(&self) -> Option<StrokeStyle> {
        let stroke = self.stroke.as_ref()?;
        let width = self.stroke_width.current();
        let dash_phase = self.dash_phase.current();

        Some(StrokeStyle {
            width,
            dash_phase,
            alignment: stroke.alignment,
            ..stroke.style.clone()
        })
    }

    /// Whether it is drawn through paths: path shapes, trimmed outlines, dashed strokes, or
    /// gradient/backdrop strokes.
    fn uses_path(&self, stroke_paint: &ShapeStyle, trim: Option<(f32, f32)>) -> bool {
        matches!(self.kind, ShapeKind::Path(_))
            || trim.is_some()
            || self.stroke.as_ref().is_some_and(|stroke| {
                !stroke.style.dash.is_empty() || !matches!(stroke_paint, ShapeStyle::Color(_))
            })
    }

    /// The polygons of the fill and of the line, flattened finely enough for `scale`.
    fn geometry(&mut self, size: Size, scale: f32) -> &PaintGeometry {
        let trim = self.current_trim();
        let stroke_width = self.stroke_width.current();
        let dash_phase = self.dash_phase.current();
        let outset = self.current_outset();
        let key = GeometryKey {
            size,
            scale,
            trim,
            stroke_width,
            dash_phase,
            outset,
        };
        let current = self.geometry.as_ref().is_some_and(|g| g.key == key);

        if !current {
            let tolerance = FLATTEN_TOLERANCE / scale.max(0.25);
            let local = Rect::new(0.0, 0.0, size.width, size.height);

            let fill = if matches!(self.kind, ShapeKind::Path(_)) || trim.is_some() {
                let mut outline = shape_path(&self.kind, local);
                if let Some((from, to)) = trim {
                    outline = outline.trimmed(from, to);
                }
                command_polygons(&polygons_with(&outline, tolerance))
            } else {
                None
            };

            let stroke = self.effective_stroke_style().and_then(|style| {
                let (polygons, paint_bounds) =
                    build_stroke_polygons(&self.kind, local, outset, trim, &style, tolerance);
                let (polygons, bounds) = command_polygons(&polygons)?;

                Some((polygons, bounds, paint_bounds))
            });

            self.geometry = Some(PaintGeometry { key, fill, stroke });
        }

        self.geometry.as_ref().expect("made above")
    }

    /// What it is filled with now: clear until it has been told.
    fn shown_fill(&self) -> ShapeStyle {
        if self.fill_set {
            self.fill.current()
        } else {
            ShapeStyle::Color(Color::CLEAR)
        }
    }

    fn shown_stroke_paint(&self) -> ShapeStyle {
        if self.stroke_paint_set {
            self.stroke_paint.current()
        } else {
            ShapeStyle::Color(Color::CLEAR)
        }
    }

    fn paint_paths(&mut self, frame: Rect, list: &mut DisplayList) {
        let fill = self.shown_fill();
        let stroke_paint = self.shown_stroke_paint();
        let trim = self.current_trim();
        let is_path = matches!(self.kind, ShapeKind::Path(_));
        let rule = match &self.kind {
            ShapeKind::Path(source) => source.rule,
            _ => FillRule::NonZero,
        };
        let paint_order = self
            .stroke
            .as_ref()
            .map_or(StrokePaintOrder::AboveFill, |s| s.paint_order);
        let kind = self.kind.clone();
        let origin = Point::new(frame.x, frame.y);
        let geometry = self.geometry(frame.size(), list.scale);

        let fill_cmd = if is_clear(&fill) {
            None
        } else if is_path || trim.is_some() {
            geometry.fill.as_ref().map(|(polygons, bounds)| {
                Command::Path(PathCommand {
                    polygons: polygons.clone(),
                    bounds: *bounds,
                    paint_bounds: None,
                    scale: 1.0,
                    offset: origin,
                    fill,
                    rule,
                })
            })
        } else {
            let (rect, radii) = shape_outline(&kind, frame);

            Some(Command::Rect(RectCommand {
                rect,
                radii,
                fill,
                border: Color::CLEAR,
                border_width: 0.0,
            }))
        };

        let stroke_cmd = if is_clear(&stroke_paint) {
            None
        } else {
            geometry
                .stroke
                .as_ref()
                .map(|(polygons, bounds, paint_bounds)| {
                    Command::Path(PathCommand {
                        polygons: polygons.clone(),
                        bounds: *bounds,
                        paint_bounds: *paint_bounds,
                        scale: 1.0,
                        offset: origin,
                        fill: stroke_paint,
                        rule: FillRule::NonZero,
                    })
                })
        };

        match paint_order {
            StrokePaintOrder::AboveFill => {
                list.commands.extend(fill_cmd);
                list.commands.extend(stroke_cmd);
            }
            StrokePaintOrder::BelowFill => {
                list.commands.extend(stroke_cmd);
                list.commands.extend(fill_cmd);
            }
        }
    }

    fn hit_stroke_path(&mut self, point: Point, frame: Rect) -> bool {
        let Some(style) = self.effective_stroke_style() else {
            return false;
        };

        let local = Rect::new(0.0, 0.0, frame.width, frame.height);
        let trim = self.current_trim();
        let outset = self.current_outset();
        let key = StrokeKey {
            size: frame.size(),
            trim,
            width: style.width,
            dash_phase: style.dash_phase,
            outset,
        };
        let kind = &self.kind;
        let polygons = self.stroke_area.polygons(key, || {
            let (polygons, _) =
                build_stroke_polygons(kind, local, outset, trim, &style, FLATTEN_TOLERANCE);
            polygons
        });

        polygons_contain(
            &polygons,
            Point::new(point.x - frame.x, point.y - frame.y),
            FillRule::NonZero,
        )
    }
}

fn format_color(color: Color) -> String {
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (r, g, b, a) = (
        to_u8(color.r),
        to_u8(color.g),
        to_u8(color.b),
        to_u8(color.a),
    );
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

fn describe_style(style: &ShapeStyle) -> String {
    match style {
        ShapeStyle::Color(color) => format_color(*color),
        ShapeStyle::Linear(_) => "linear gradient".to_owned(),
        ShapeStyle::Radial(_) => "radial gradient".to_owned(),
        ShapeStyle::Elliptical(_) => "elliptical gradient".to_owned(),
        ShapeStyle::Angular(_) => "angular gradient".to_owned(),
        ShapeStyle::Backdrop(_) => "backdrop".to_owned(),
    }
}

fn push_rect_stroke(
    commands: &mut Vec<Command>,
    rect: Rect,
    radii: CornerRadii,
    stroke_color: Color,
    width: f32,
    alignment: StrokeAlignment,
    double: bool,
) {
    if !(width > 0.0 && width.is_finite()) || stroke_color.a <= 0.0 {
        return;
    }

    let outer_delta = match alignment {
        StrokeAlignment::Inside => 0.0,
        StrokeAlignment::Center => width * 0.5,
        StrokeAlignment::Outside => width,
    };

    let mut emit_band = |delta: f32, band_width: f32| {
        let (band_rect, band_radii) = adjust_outline(rect, radii, delta);
        if drawable(band_rect) {
            commands.push(Command::Rect(RectCommand {
                rect: band_rect,
                radii: band_radii,
                fill: ShapeStyle::Color(Color::CLEAR),
                border: stroke_color,
                border_width: band_width,
            }));
        }
    };

    if double {
        let band = width / 3.0;
        emit_band(outer_delta, band);
        emit_band(outer_delta - 2.0 * band, band);
    } else {
        emit_band(outer_delta, width);
    }
}

impl ElementKind for ShapeElement {
    fn name(&self) -> &'static str {
        "Shape"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.detail = match &self.kind {
            ShapeKind::Rectangle => "Rectangle".to_owned(),
            ShapeKind::RoundedRectangle(radii) => {
                out.metrics.corner_radii = Some(*radii);
                format!("RoundedRectangle {:.0}", radii.top_left)
            }
            ShapeKind::Capsule => "Capsule".to_owned(),
            ShapeKind::Circle => "Circle".to_owned(),
            ShapeKind::Path(_) => "Path".to_owned(),
        };

        if self.is_animating() {
            out.badges.animating = true;
        }

        if self.filled {
            let fill = self.fill.current();
            out.property("fill", describe_style(&fill));
            if let ShapeStyle::Color(color) = fill {
                out.swatch("fill", color);
            }
        }

        if self.stroke.is_some() {
            let paint = self.stroke_paint.current();
            let width = self.stroke_width.current();
            out.metrics.border_width = Some(width);
            out.property(
                "stroke",
                format!("{} ({:.1} px)", describe_style(&paint), width),
            );
            if let ShapeStyle::Color(color) = paint {
                out.swatch("stroke", color);
            }
        }

        if let Some((from, to)) = self.current_trim() {
            out.property("trim", format!("{from:.2}..{to:.2}"));
        }
    }

    /// Exactly what is proposed, and the ideal size where nothing is: no other minimum or maximum
    /// than what is asked.
    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        proposal.replacing_unspecified(DEFAULT_IDEAL_SIZE)
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame = layout.frame_of(id);

        if !drawable(frame) {
            return;
        }

        list.animating |= self.is_animating();

        let trim = self.current_trim();
        let stroke_paint = self.shown_stroke_paint();

        if self.uses_path(&stroke_paint, trim) {
            self.paint_paths(frame, list);

            return;
        }

        let (raw_rect, raw_radii) = shape_outline(&self.kind, frame);
        let (rect, radii) = adjust_outline(raw_rect, raw_radii, self.current_outset());
        if !drawable(rect) {
            return;
        }

        // A line makes a shape unfilled unless it is filled too.
        let fill = self.shown_fill();

        let Some(stroke) = &self.stroke else {
            list.commands.push(Command::Rect(RectCommand {
                rect,
                radii,
                fill,
                border: Color::CLEAR,
                border_width: 0.0,
            }));

            return;
        };

        let ShapeStyle::Color(stroke_color) = stroke_paint else {
            return;
        };
        let width = self.stroke_width.current();
        let alignment = stroke.alignment;
        let paint_order = stroke.paint_order;
        let double = stroke.style.double;

        if alignment == StrokeAlignment::Inside
            && paint_order == StrokePaintOrder::AboveFill
            && !double
        {
            let (border, border_width) = if width > 0.0 && width.is_finite() {
                (stroke_color, width)
            } else {
                (Color::CLEAR, 0.0)
            };

            list.commands.push(Command::Rect(RectCommand {
                rect,
                radii,
                fill,
                border,
                border_width,
            }));

            return;
        }

        let push_fill = |commands: &mut Vec<Command>| {
            if !is_clear(&fill) {
                commands.push(Command::Rect(RectCommand {
                    rect,
                    radii,
                    fill: fill.clone(),
                    border: Color::CLEAR,
                    border_width: 0.0,
                }));
            }
        };

        match paint_order {
            StrokePaintOrder::AboveFill => {
                push_fill(&mut list.commands);
                push_rect_stroke(
                    &mut list.commands,
                    rect,
                    radii,
                    stroke_color,
                    width,
                    alignment,
                    double,
                );
            }
            StrokePaintOrder::BelowFill => {
                push_rect_stroke(
                    &mut list.commands,
                    rect,
                    radii,
                    stroke_color,
                    width,
                    alignment,
                    double,
                );
                push_fill(&mut list.commands);
            }
        }
    }

    fn fills_hit_frame(&self) -> bool {
        self.filled || self.stroke.is_none()
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        _path: &mut Vec<ElementId>,
    ) -> bool {
        let frame = layout.frame_of(id);

        // Filled, or with neither fill nor line (which fills with the foreground): hit inside.
        if self.fills_hit_frame() && self.kind.contains(point, frame, &mut self.fill_area) {
            return true;
        }

        let Some(stroke) = &self.stroke else {
            return false;
        };

        let trim = self.current_trim();
        let stroke_paint = self.shown_stroke_paint();
        if self.uses_path(&stroke_paint, trim) || stroke.style.double {
            return self.hit_stroke_path(point, frame);
        }

        let width = self.stroke_width.current();
        if !(width > 0.0 && width.is_finite()) {
            return false;
        }

        // A shape with only a line is hit on the line, so that it does not block what it outlines.
        let (raw_rect, raw_radii) = shape_outline(&self.kind, frame);
        let (rect, radii) = adjust_outline(raw_rect, raw_radii, self.current_outset());
        let (outer_grow, inner_shrink) = match stroke.alignment {
            StrokeAlignment::Inside => (0.0, width),
            StrokeAlignment::Center => (width * 0.5, width * 0.5),
            StrokeAlignment::Outside => (width, 0.0),
        };
        let (outer_rect, outer_radii) = adjust_outline(rect, radii, outer_grow);
        let (inner_rect, inner_radii) = adjust_outline(rect, radii, -inner_shrink);

        outline_contains(outer_rect, outer_radii, point)
            && !outline_contains(inner_rect, inner_radii, point)
    }
}

fn set_or_glide<T: PartialEq + Interpolate>(
    slot: &mut Animated<T>,
    initialized: &mut bool,
    value: T,
    animation: Option<&Animation>,
) -> Change {
    if !*initialized {
        slot.set(value, None);
        *initialized = true;

        return Change::Paint;
    }

    crate::graphics::effects::glide(slot, value, animation)
}

impl ViewNode for Shape {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        crate::view::same_kind(self, other)
    }

    /// Updates bound fill, stroke paint, stroke width, dash phase, trim bounds, outset, and static
    /// stroke settings in place without remounting the element.
    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Shape>()) else {
            return false;
        };

        if self.kind != old.kind
            || self.fill.is_some() != old.fill.is_some()
            || self.stroke.is_some() != old.stroke.is_some()
            || self.trim.is_some() != old.trim.is_some()
            || self.outset.is_some() != old.outset.is_some()
        {
            return false;
        }

        if let Some(new_stroke) = &self.stroke {
            let static_changed = old
                .stroke
                .as_ref()
                .is_none_or(|old_stroke| !new_stroke.static_eq(old_stroke));

            if static_changed {
                let updated = context
                    .tree()
                    .update_kind::<ShapeElement>(id, |shape| {
                        shape.stroke = Some(new_stroke.clone());
                        shape.geometry = None;
                        shape.stroke_area.clear();

                        Change::Paint
                    })
                    .is_some();

                if !updated {
                    return false;
                }
            }
        }

        let filled = self.fill.as_ref().is_none_or(|fill| {
            context.rebind::<ShapeElement, ShapeStyle>(id, "fill", fill.clone())
        });
        let stroked = self.stroke.as_ref().is_none_or(|stroke| {
            context.rebind::<ShapeElement, ShapeStyle>(id, "stroke", stroke.paint.clone())
                && context.rebind::<ShapeElement, f32>(id, "stroke_width", stroke.width.clone())
                && context.rebind::<ShapeElement, f32>(id, "dash_phase", stroke.dash_phase.clone())
        });
        let trimmed = self.trim.as_ref().is_none_or(|trim| {
            context.rebind::<ShapeElement, f32>(id, "trim_from", trim.from.clone())
                && context.rebind::<ShapeElement, f32>(id, "trim_to", trim.to.clone())
        });
        let outset = self
            .outset
            .as_ref()
            .is_none_or(|outset| context.rebind::<ShapeElement, f32>(id, "outset", outset.clone()));

        filled && stroked && trimmed && outset
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let initial_width = self
            .stroke
            .as_ref()
            .and_then(|s| s.width.static_value().copied())
            .unwrap_or(0.0);
        let initial_phase = self
            .stroke
            .as_ref()
            .and_then(|s| s.dash_phase.static_value().copied())
            .unwrap_or(0.0);

        let id = context.tree().insert(ShapeElement {
            kind: self.kind.clone(),
            filled: self.fill.is_some(),
            stroke: self.stroke.clone(),
            fill: Animated::new(ShapeStyle::Color(Color::CLEAR)),
            fill_set: false,
            stroke_paint: Animated::new(ShapeStyle::Color(Color::CLEAR)),
            stroke_paint_set: false,
            stroke_width: Animated::new(initial_width),
            stroke_width_set: false,
            dash_phase: Animated::new(initial_phase),
            dash_phase_set: false,
            trimmed: self.trim.is_some(),
            trim_from: Animated::new(0.0),
            trim_from_set: false,
            trim_to: Animated::new(1.0),
            trim_to_set: false,
            has_outset: self.outset.is_some(),
            outset: Animated::new(0.0),
            outset_set: false,
            fill_area: AreaCache::default(),
            stroke_area: StrokeAreaCache::default(),
            geometry: None,
        });

        let set_fill =
            |shape: &mut ShapeElement, fill: ShapeStyle, animation: Option<&Animation>| {
                let same = shape.fill_set && *shape.fill.target() == fill;

                shape.fill.set(fill, animation);
                shape.fill_set = true;

                // Set to what it was, nothing is drawn differently.
                if same { Change::None } else { Change::Paint }
            };

        if let Some(fill) = &self.fill {
            context.bind_animated_as(id, "fill", fill.clone(), set_fill);
        }

        if let Some(stroke) = &self.stroke {
            context.bind_animated_as(
                id,
                "stroke",
                stroke.paint.clone(),
                |shape: &mut ShapeElement, paint, animation| {
                    set_or_glide(
                        &mut shape.stroke_paint,
                        &mut shape.stroke_paint_set,
                        paint,
                        animation,
                    )
                },
            );
            context.bind_animated_as(
                id,
                "stroke_width",
                stroke.width.clone(),
                |shape: &mut ShapeElement, width, animation| {
                    set_or_glide(
                        &mut shape.stroke_width,
                        &mut shape.stroke_width_set,
                        width,
                        animation,
                    )
                },
            );
            context.bind_animated_as(
                id,
                "dash_phase",
                stroke.dash_phase.clone(),
                |shape: &mut ShapeElement, phase, animation| {
                    set_or_glide(
                        &mut shape.dash_phase,
                        &mut shape.dash_phase_set,
                        phase,
                        animation,
                    )
                },
            );
        } else if self.fill.is_none() {
            // With neither a fill nor a line, a shape is filled with the foreground.
            let foreground = Prop::from_environment(|environment| {
                ShapeStyle::Color(environment.get::<ForegroundKey>())
            });

            context.bind_animated(id, foreground, set_fill);
        }

        if let Some(trim) = &self.trim {
            context.bind_animated_as(
                id,
                "trim_from",
                trim.from.clone(),
                |shape: &mut ShapeElement, from, animation| {
                    set_or_glide(
                        &mut shape.trim_from,
                        &mut shape.trim_from_set,
                        from,
                        animation,
                    )
                },
            );
            context.bind_animated_as(
                id,
                "trim_to",
                trim.to.clone(),
                |shape: &mut ShapeElement, to, animation| {
                    set_or_glide(&mut shape.trim_to, &mut shape.trim_to_set, to, animation)
                },
            );
        }

        if let Some(outset) = &self.outset {
            context.bind_animated_as(
                id,
                "outset",
                outset.clone(),
                |shape: &mut ShapeElement, offset, animation| {
                    set_or_glide(&mut shape.outset, &mut shape.outset_set, offset, animation)
                },
            );
        }

        id
    }
}

/// The command that fills `path` with `fill`, with its origin at `origin`. Every subpath counts as
/// closed. None when nothing is enclosed.
pub(crate) fn fill_command(
    path: &Path,
    fill: ShapeStyle,
    rule: FillRule,
    origin: Point,
    scale: f32,
) -> Option<Command> {
    let tolerance = FLATTEN_TOLERANCE / scale.max(0.25);
    let (polygons, bounds) = command_polygons(&polygons_with(path, tolerance))?;

    Some(Command::Path(PathCommand {
        polygons,
        bounds,
        paint_bounds: None,
        scale: 1.0,
        offset: origin,
        fill,
        rule,
    }))
}

/// The command that draws the line along `path`, with its origin at `origin`. None when the line
/// has no area.
pub(crate) fn stroke_command(
    path: &Path,
    style: &StrokeStyle,
    paint: ShapeStyle,
    origin: Point,
    scale: f32,
) -> Option<Command> {
    let tolerance = FLATTEN_TOLERANCE / scale.max(0.25);
    let polygons = polygons_with(&path.stroked(style, tolerance), tolerance);
    let (polygons, bounds) = command_polygons(&polygons)?;

    Some(Command::Path(PathCommand {
        polygons,
        bounds,
        paint_bounds: None,
        scale: 1.0,
        offset: origin,
        fill: paint,
        rule: FillRule::NonZero,
    }))
}

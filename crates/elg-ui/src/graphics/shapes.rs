//! Shapes, which fill what they are offered, and where they are hit.

use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::paint::{DisplayList, is_clear};
use crate::layout::Layout;
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::{Animated, Animation};
use elg_geometry::{
    BorderWidth, CornerRadii, CornerStyle, FillRule, Path, Point, Polyline, ProposedSize, Rect,
    Size, StrokeStyle,
};
use elg_paint::{Color, ShapeStyle};
use elg_render::display::{Command, PathCommand, RectCommand};
use std::rc::Rc;
use std::sync::Arc;

/// What a shape reports when nothing is proposed.
const DEFAULT_IDEAL_SIZE: Size = Size::new(10.0, 10.0);

/// How finely outlines are cut into straight lines to tell what is inside: a quarter point.
const FLATTEN_TOLERANCE: f32 = 0.25;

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
    RoundedRectangle(CornerRadii, CornerStyle),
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
            (
                Self::RoundedRectangle(one, style_one),
                Self::RoundedRectangle(other, style_other),
            ) => one == other && style_one == style_other,
            (Self::Path(one), Self::Path(other)) => Rc::ptr_eq(one, other),
            _ => false,
        }
    }
}

/// A line along the edge of a shape.
#[derive(Clone, PartialEq)]
pub(crate) struct ShapeStroke {
    color: Prop<Color>,
    width: BorderWidth,
    /// On the edge; if not, inside it.
    centered: bool,
    style: StrokeStyle,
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
}

#[crate::dot_helpers]
impl Shape {
    fn of(kind: ShapeKind) -> Self {
        Self {
            kind,
            fill: None,
            stroke: None,
        }
    }

    pub fn rectangle() -> Self {
        Self::of(ShapeKind::Rectangle)
    }

    /// A rectangle with the same rounding on every corner, at most half its shorter side.
    pub fn rounded_rectangle(radius: f32) -> Self {
        Self::rounded_rectangle_radii(CornerRadii::all(radius))
    }

    /// A rectangle with continuous (squircle) rounding on every corner.
    pub fn continuous_rounded_rectangle(radius: f32) -> Self {
        Self::rounded_rectangle_with_style(CornerRadii::all(radius), CornerStyle::Continuous)
    }

    /// A rectangle with a radius for each corner, each at most half its shorter side.
    pub fn rounded_rectangle_radii(radii: CornerRadii) -> Self {
        Self::rounded_rectangle_with_style(radii, CornerStyle::Circular)
    }

    /// A rectangle with per-corner radii and the chosen [`CornerStyle`].
    pub fn rounded_rectangle_with_style(radii: CornerRadii, style: CornerStyle) -> Self {
        Self::of(ShapeKind::RoundedRectangle(radii, style))
    }

    /// Chooses how a rounded rectangle's corners curve into its straight edges.
    pub fn corner_style(mut self, style: impl Into<CornerStyle>) -> Self {
        let style = style.into();
        if let ShapeKind::RoundedRectangle(_, current) = &mut self.kind {
            *current = style;
        }

        self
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

    /// A line of `width` points along the edge, half of it outside.
    pub fn stroke(self, color: impl IntoProp<Color>, width: impl Number) -> Self {
        let width = width.to_f32();
        self.stroke_styled(
            color,
            StrokeStyle {
                width,
                ..StrokeStyle::default()
            },
        )
    }

    /// A line with caps, joins and dashes along the edge, half of it outside.
    pub fn stroke_styled(mut self, color: impl IntoProp<Color>, style: StrokeStyle) -> Self {
        self.stroke = Some(ShapeStroke {
            color: color.into_prop(),
            width: BorderWidth::Points(style.width),
            centered: true,
            style,
        });

        self
    }

    /// A line of `width` inside the edge (logical points or [`BorderWidth::Hairline`]). A path
    /// has no inside to move it to: its line is on the edge.
    pub fn stroke_border(
        mut self,
        color: impl IntoProp<Color>,
        width: impl Into<BorderWidth>,
    ) -> Self {
        let width = width.into();
        self.stroke = Some(ShapeStroke {
            color: color.into_prop(),
            width,
            centered: false,
            style: StrokeStyle {
                width: width.resolve(1.0),
                ..StrokeStyle::default()
            },
        });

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

/// Filling and stroking, for anything that is a shape.
#[crate::dot_helpers]
pub trait ShapeExt: IntoShape + Sized {
    fn fill(self, style: impl IntoProp<ShapeStyle>) -> Shape {
        self.into_shape().fill(style)
    }

    fn stroke(self, color: impl IntoProp<Color>, width: impl Number) -> Shape {
        let width = width.to_f32();
        self.into_shape().stroke(color, width)
    }

    fn stroke_border(self, color: impl IntoProp<Color>, width: impl Into<BorderWidth>) -> Shape {
        self.into_shape().stroke_border(color, width)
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
        ShapeKind::RoundedRectangle(radii, _) => (frame, *radii),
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

/// A rounded rectangle as a path, with a radius per corner and corner style.
fn rounded_rect_path(r: Rect, radii: CornerRadii, style: CornerStyle) -> Path {
    let mut path = Path::new();
    path.add_rounded_rect_radii(r, radii, style);
    path
}

fn corner_style_of(kind: &ShapeKind) -> CornerStyle {
    match kind {
        ShapeKind::RoundedRectangle(_, style) => *style,
        _ => CornerStyle::Circular,
    }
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

        return rounded_rect_path(rect, radii, corner_style_of(kind));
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
    /// Whether this shape's fill and clip must be rendered as a flattened vector path (true for
    /// arbitrary paths and continuous squircle corners; false for analytic circular SDF shapes).
    pub(crate) fn is_path_like(&self) -> bool {
        matches!(
            self,
            ShapeKind::Path(_) | ShapeKind::RoundedRectangle(_, CornerStyle::Continuous)
        )
    }

    /// For a path or continuous rounded rectangle, what covers it in `frame` as a command that
    /// masks, flattened for `scale`; `None` for circular rounded rectangles, which clip
    /// analytically, and for an empty path.
    pub(crate) fn mask(&self, frame: Rect, scale: f32) -> Option<PathCommand> {
        if !self.is_path_like() {
            return None;
        }

        let rule = match self {
            ShapeKind::Path(source) => source.rule,
            _ => FillRule::NonZero,
        };
        let local = Rect::new(0.0, 0.0, frame.width, frame.height);
        let tolerance = FLATTEN_TOLERANCE / scale.max(0.25);
        let (polygons, bounds) =
            command_polygons(&polygons_with(&shape_path(self, local), tolerance))?;

        Some(PathCommand {
            polygons,
            bounds,
            scale: 1.0,
            offset: Point::new(frame.x, frame.y),
            fill: ShapeStyle::Color(Color::WHITE),
            rule,
        })
    }

    /// Whether `point` is inside the shape placed in `frame`: by its outline for circular rounded
    /// rectangles, and by its path and fill rule for paths and continuous squircles.
    pub(crate) fn contains(&self, point: Point, frame: Rect, cache: &mut AreaCache) -> bool {
        if !self.is_path_like() {
            let (rect, radii) = shape_outline(self, frame);

            return outline_contains(rect, radii, point);
        }

        let rule = match self {
            ShapeKind::Path(source) => source.rule,
            _ => FillRule::NonZero,
        };
        let local = Rect::new(0.0, 0.0, frame.width, frame.height);
        let polygons = cache.polygons(frame.size(), || polygons_of(&shape_path(self, local)));

        polygons_contain(
            &polygons,
            Point::new(point.x - frame.x, point.y - frame.y),
            rule,
        )
    }
}

/// What a shape drawn through paths is made of, for a frame size and a scale.
struct PaintGeometry {
    size: Size,
    scale: f32,
    fill: Option<(Arc<Vec<Polyline>>, Rect)>,
    stroke: Option<(Arc<Vec<Polyline>>, Rect)>,
}

struct ShapeElement {
    kind: ShapeKind,
    /// Whether the shape was given a fill.
    filled: bool,
    stroke: Option<ShapeStroke>,
    /// What it is filled with, once it has been told. Colours glide when they are set in an
    /// animation.
    fill: Animated<ShapeStyle>,
    fill_set: bool,
    stroke_color: Animated<Color>,
    fill_area: AreaCache,
    stroke_area: AreaCache,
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

impl ShapeElement {
    /// Whether it is drawn through paths: paths, continuous squircles, and dashed lines of any
    /// shape.
    fn uses_path(&self) -> bool {
        self.kind.is_path_like()
            || self
                .stroke
                .as_ref()
                .is_some_and(|s| !s.style.dash.is_empty())
    }

    /// The polygons of the fill and of the line, flattened finely enough for `scale`.
    fn geometry(&mut self, size: Size, scale: f32) -> &PaintGeometry {
        let current = self
            .geometry
            .as_ref()
            .is_some_and(|g| g.size == size && g.scale == scale);

        if !current {
            let tolerance = FLATTEN_TOLERANCE / scale.max(0.25);
            let local = Rect::new(0.0, 0.0, size.width, size.height);
            let outline = shape_path(&self.kind, local);

            let fill = self
                .kind
                .is_path_like()
                .then(|| command_polygons(&polygons_with(&outline, tolerance)))
                .flatten();

            let stroke = self.stroke.as_ref().and_then(|stroke| {
                let width = stroke.width.resolve(scale);
                let mut style = stroke.style.clone();
                style.width = width;
                let line = self.line_path(stroke, width, &outline, local);

                command_polygons(&polygons_with(&line.stroked(&style, tolerance), tolerance))
            });

            self.geometry = Some(PaintGeometry {
                size,
                scale,
                fill,
                stroke,
            });
        }

        self.geometry.as_ref().expect("made above")
    }

    /// The path the line follows: the outline, or inside it for a line inside the edge.
    fn line_path(&self, stroke: &ShapeStroke, width: f32, outline: &Path, local: Rect) -> Path {
        if stroke.centered || matches!(self.kind, ShapeKind::Path(_)) {
            return outline.clone();
        }

        let (rect, radii) = shape_outline(&self.kind, local);
        let half = width / 2.0;
        let shrink = |r: f32| if r > 0.0 { (r - half).max(0.0) } else { 0.0 };

        rounded_rect_path(
            rect.inset(half),
            CornerRadii {
                top_left: shrink(radii.top_left),
                top_right: shrink(radii.top_right),
                bottom_right: shrink(radii.bottom_right),
                bottom_left: shrink(radii.bottom_left),
            },
            corner_style_of(&self.kind),
        )
    }

    /// What it is filled with now: clear until it has been told.
    fn shown_fill(&self) -> ShapeStyle {
        if self.fill_set {
            self.fill.current()
        } else {
            ShapeStyle::Color(Color::CLEAR)
        }
    }

    fn paint_paths(&mut self, frame: Rect, list: &mut DisplayList) {
        let fill = self.shown_fill();
        let stroke_color = self.stroke_color.current();
        let is_path_fill = self.kind.is_path_like();
        let rule = match &self.kind {
            ShapeKind::Path(source) => source.rule,
            _ => FillRule::NonZero,
        };
        let kind = self.kind.clone();
        let origin = Point::new(frame.x, frame.y);
        let geometry = self.geometry(frame.size(), list.scale);

        if is_path_fill {
            if let Some((polygons, bounds)) = &geometry.fill
                && !is_clear(&fill)
            {
                list.commands.push(Command::Path(PathCommand {
                    polygons: polygons.clone(),
                    bounds: *bounds,
                    scale: 1.0,
                    offset: origin,
                    fill,
                    rule,
                }));
            }
        } else if !is_clear(&fill) {
            let (rect, radii) = shape_outline(&kind, frame);

            list.commands.push(Command::Rect(RectCommand {
                rect,
                radii,
                fill,
                border: Color::CLEAR,
                border_width: 0.0,
            }));
        }

        if let Some((polygons, bounds)) = &geometry.stroke {
            list.commands.push(Command::Path(PathCommand {
                polygons: polygons.clone(),
                bounds: *bounds,
                scale: 1.0,
                offset: origin,
                fill: ShapeStyle::Color(stroke_color),
                rule: FillRule::NonZero,
            }));
        }
    }

    fn hit_stroke_path(&mut self, point: Point, frame: Rect) -> bool {
        let Some(stroke) = &self.stroke else {
            return false;
        };

        let local = Rect::new(0.0, 0.0, frame.width, frame.height);
        let kind = &self.kind;
        let hit_width = stroke.width.resolve(1.0);

        let polygons = self.stroke_area.polygons(frame.size(), || {
            let mut line = shape_path(kind, local);

            if !stroke.centered && !matches!(kind, ShapeKind::Path(_)) {
                // Inside the edge: the outline taken in by half the width.
                let (rect, radii) = shape_outline(kind, local);
                let half = hit_width / 2.0;
                let shrink = |r: f32| if r > 0.0 { (r - half).max(0.0) } else { 0.0 };

                line = rounded_rect_path(
                    rect.inset(half),
                    CornerRadii {
                        top_left: shrink(radii.top_left),
                        top_right: shrink(radii.top_right),
                        bottom_right: shrink(radii.bottom_right),
                        bottom_left: shrink(radii.bottom_left),
                    },
                    corner_style_of(kind),
                );
            }

            let mut style = stroke.style.clone();
            style.width = hit_width;

            polygons_of(&line.stroked(&style, FLATTEN_TOLERANCE))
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

impl ElementKind for ShapeElement {
    fn name(&self) -> &'static str {
        "Shape"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.detail = match &self.kind {
            ShapeKind::Rectangle => "Rectangle".to_owned(),
            ShapeKind::RoundedRectangle(radii, style) => {
                out.metrics.corner_radii = Some(*radii);
                match style {
                    CornerStyle::Circular => format!("RoundedRectangle {:.0}", radii.top_left),
                    CornerStyle::Continuous => {
                        format!("RoundedRectangle {:.0} (continuous)", radii.top_left)
                    }
                }
            }
            ShapeKind::Capsule => "Capsule".to_owned(),
            ShapeKind::Circle => "Circle".to_owned(),
            ShapeKind::Path(_) => "Path".to_owned(),
        };

        if self.fill.animating() || self.stroke_color.animating() {
            out.badges.animating = true;
        }

        if self.filled {
            match self.fill.current() {
                ShapeStyle::Color(color) => {
                    out.property("fill", format_color(color));
                    out.swatch("fill", color);
                }
                ShapeStyle::Linear(_) => out.property("fill", "linear gradient"),
                ShapeStyle::Radial(_) => out.property("fill", "radial gradient"),
                ShapeStyle::Elliptical(_) => out.property("fill", "elliptical gradient"),
                ShapeStyle::Angular(_) => out.property("fill", "angular gradient"),
                ShapeStyle::Backdrop(_) => out.property("fill", "backdrop"),
            }
        }

        if let Some(stroke) = &self.stroke {
            let color = self.stroke_color.current();
            let width_label = match stroke.width {
                BorderWidth::Hairline => "hairline".to_owned(),
                BorderWidth::Points(w) => format!("{w:.1} px"),
            };
            out.metrics.border_width = Some(stroke.width.resolve(1.0));
            out.property("stroke", format!("{} ({width_label})", format_color(color)));
            out.swatch("stroke", color);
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

        list.animating |= self.fill.animating() || self.stroke_color.animating();

        if self.uses_path() {
            self.paint_paths(frame, list);

            return;
        }

        let (rect, radii) = shape_outline(&self.kind, frame);

        // A line makes a shape unfilled unless it is filled too.
        let fill = self.shown_fill();
        let stroke_color = self.stroke_color.current();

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

        let stroke_width = stroke.width.resolve(list.scale);

        if !stroke.centered {
            list.commands.push(Command::Rect(RectCommand {
                rect,
                radii,
                fill,
                border: stroke_color,
                border_width: stroke_width,
            }));

            return;
        }

        // On the edge: the line straddles it, so it is a border of a rectangle grown by half.
        if !is_clear(&fill) {
            list.commands.push(Command::Rect(RectCommand {
                rect,
                radii,
                fill,
                border: Color::CLEAR,
                border_width: 0.0,
            }));
        }

        let half = stroke_width / 2.0;
        let grow = |r: f32| if r > 0.0 { r + half } else { 0.0 };

        list.commands.push(Command::Rect(RectCommand {
            rect: rect.inset(-half),
            radii: CornerRadii {
                top_left: grow(radii.top_left),
                top_right: grow(radii.top_right),
                bottom_right: grow(radii.bottom_right),
                bottom_left: grow(radii.bottom_left),
            },
            fill: ShapeStyle::Color(Color::CLEAR),
            border: stroke_color,
            border_width: stroke_width,
        }));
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

        if self.uses_path() {
            return self.hit_stroke_path(point, frame);
        }

        // A shape with only a line is hit on the line, so that it does not block what it outlines.
        let (rect, radii) = shape_outline(&self.kind, frame);
        let hit_width = stroke.width.resolve(1.0);
        let outer_grow = if stroke.centered {
            hit_width / 2.0
        } else {
            0.0
        };
        let inner_shrink = if stroke.centered {
            hit_width / 2.0
        } else {
            hit_width
        };
        let adjust = |radii: CornerRadii, delta: f32| {
            let r = |value: f32| {
                if value > 0.0 {
                    (value + delta).max(0.0)
                } else {
                    0.0
                }
            };

            CornerRadii {
                top_left: r(radii.top_left),
                top_right: r(radii.top_right),
                bottom_right: r(radii.bottom_right),
                bottom_left: r(radii.bottom_left),
            }
        };

        outline_contains(rect.inset(-outer_grow), adjust(radii, outer_grow), point)
            && !outline_contains(
                rect.inset(inner_shrink),
                adjust(radii, -inner_shrink),
                point,
            )
    }
}

impl ViewNode for Shape {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        crate::view::same_kind(self, other)
    }

    /// Gives the shape its new fill and colour of its line. Its outline and the width and style of the line are not
    /// bound, and have to be the same, or the shape is made again.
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
        let same_line = match (&self.stroke, &old.stroke) {
            (Some(one), Some(other)) => {
                one.width == other.width
                    && one.centered == other.centered
                    && one.style == other.style
            }
            (None, None) => true,
            _ => false,
        };

        if self.kind != old.kind || !same_line || self.fill.is_some() != old.fill.is_some() {
            return false;
        }

        let filled = self.fill.as_ref().is_none_or(|fill| {
            context.rebind::<ShapeElement, ShapeStyle>(id, "fill", fill.clone())
        });
        let stroked = self.stroke.as_ref().is_none_or(|stroke| {
            context.rebind::<ShapeElement, Color>(id, "stroke", stroke.color.clone())
        });

        filled && stroked
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(ShapeElement {
            kind: self.kind.clone(),
            filled: self.fill.is_some(),
            stroke: self.stroke.clone(),
            fill: Animated::new(ShapeStyle::Color(Color::CLEAR)),
            fill_set: false,
            stroke_color: Animated::new(Color::CLEAR),
            fill_area: AreaCache::default(),
            stroke_area: AreaCache::default(),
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
                stroke.color.clone(),
                |shape: &mut ShapeElement, color, animation| {
                    crate::graphics::effects::glide(&mut shape.stroke_color, color, animation)
                },
            );
        } else if self.fill.is_none() {
            // With neither a fill nor a line, a shape is filled with the foreground.
            let foreground = Prop::from_environment(|environment| environment.foreground_style());

            context.bind_animated(id, foreground, set_fill);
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
    color: Color,
    origin: Point,
    scale: f32,
) -> Option<Command> {
    let tolerance = FLATTEN_TOLERANCE / scale.max(0.25);
    let polygons = polygons_with(&path.stroked(style, tolerance), tolerance);
    let (polygons, bounds) = command_polygons(&polygons)?;

    Some(Command::Path(PathCommand {
        polygons,
        bounds,
        scale: 1.0,
        offset: origin,
        fill: ShapeStyle::Color(color),
        rule: FillRule::NonZero,
    }))
}

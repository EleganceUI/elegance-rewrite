//! SVG document parser and display-command builder.
//!
//! Parses core SVG elements (`<svg>`, `<g>`, `<path>`, `<rect>`, `<circle>`, `<ellipse>`,
//! `<line>`, `<polyline>`, `<polygon>`, `<defs>`, `<linearGradient>`, `<radialGradient>`,
//! `<stop>`) into an immutable [`SvgDocument`] that renders directly to GPU vector commands.

use crate::graphics::paint::{append_faded, draw_bounds, is_clear};
use crate::graphics::shapes::fill_command;
use crate::graphics::svg::color::{SvgPaint, parse_color, parse_paint};
use crate::graphics::svg::transform::{parse_number_list, parse_transform};
use crate::graphics::svg::xml::{XmlElement, parse_xml};
use crate::layout::modifiers::ContentMode;
use elg_core::Error;
use elg_geometry::{
    CornerRadii, FillRule, LineCap, LineJoin, Path, Point, Rect, Size, StrokeStyle, Transform2D,
};
use elg_paint::{
    Color, GradientStop, LinearGradient, RadialGradient, ShapeStyle, Stops, UnitPoint,
};
use elg_render::display::{Clip, Command};
use std::collections::{HashMap, HashSet};

/// Maximum number of `<defs>` gradient entries stored per document.
const MAX_DEFS: usize = 512;
/// Maximum number of `<stop>` elements per gradient.
const MAX_STOPS: usize = 256;
/// Maximum number of coordinate pairs in `<polyline>` or `<polygon>`.
const MAX_POINTS: usize = 16_384;
/// Maximum number of dash lengths in `stroke-dasharray`.
const MAX_DASH_SEGMENTS: usize = 64;
/// Maximum magnitude accepted for SVG coordinate/dimension numbers.
const MAX_COORD: f32 = 1e9;
/// Default fallback size when an `<svg>` has neither `viewBox` nor explicit dimensions.
const DEFAULT_SIZE: Size = Size::new(24.0, 24.0);
/// Base flattening tolerance in logical points.
const FLATTEN_TOLERANCE: f32 = 0.25;

/// Horizontal or vertical alignment component of `preserveAspectRatio`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AspectAlign {
    Min,
    Mid,
    Max,
}

impl AspectAlign {
    fn fraction(self) -> f32 {
        match self {
            Self::Min => 0.0,
            Self::Mid => 0.5,
            Self::Max => 1.0,
        }
    }
}

/// Parsed `preserveAspectRatio` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreserveAspectRatio {
    None,
    Meet(AspectAlign, AspectAlign),
    Slice(AspectAlign, AspectAlign),
}

impl Default for PreserveAspectRatio {
    fn default() -> Self {
        Self::Meet(AspectAlign::Mid, AspectAlign::Mid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum GradientUnits {
    #[default]
    ObjectBoundingBox,
    UserSpaceOnUse,
}

#[derive(Debug, Clone)]
enum StopColor {
    CurrentColor,
    Color(Color),
}

#[derive(Debug, Clone)]
struct SvgStop {
    offset: f32,
    color: StopColor,
    opacity: f32,
}

#[derive(Debug, Clone)]
enum GradientKind {
    Linear {
        x1: Option<f32>,
        y1: Option<f32>,
        x2: Option<f32>,
        y2: Option<f32>,
    },
    Radial {
        cx: Option<f32>,
        cy: Option<f32>,
        r: Option<f32>,
    },
}

#[derive(Debug, Clone)]
struct RawGradient {
    kind: GradientKind,
    units: Option<GradientUnits>,
    transform: Option<Transform2D>,
    stops: Vec<SvgStop>,
    href: Option<String>,
}

#[derive(Debug, Clone)]
enum ResolvedGradientKind {
    Linear { x1: f32, y1: f32, x2: f32, y2: f32 },
    Radial { cx: f32, cy: f32, r: f32 },
}

#[derive(Debug, Clone)]
struct SvgGradient {
    kind: ResolvedGradientKind,
    units: GradientUnits,
    transform: Transform2D,
    stops: Vec<SvgStop>,
}

/// Inherited SVG presentation state while walking the element tree.
#[derive(Debug, Clone)]
struct InheritedStyle {
    fill: SvgPaint,
    fill_opacity: f32,
    fill_rule: FillRule,
    stroke: SvgPaint,
    stroke_opacity: f32,
    stroke_width: f32,
    stroke_linecap: LineCap,
    stroke_linejoin: LineJoin,
    stroke_miterlimit: f32,
    stroke_dasharray: Vec<f32>,
    stroke_dashoffset: f32,
    color: Option<Color>,
    visible: bool,
}

impl Default for InheritedStyle {
    fn default() -> Self {
        Self {
            fill: SvgPaint::Color(Color::BLACK),
            fill_opacity: 1.0,
            fill_rule: FillRule::NonZero,
            stroke: SvgPaint::None,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            stroke_linecap: LineCap::Butt,
            stroke_linejoin: LineJoin::Miter,
            stroke_miterlimit: 4.0,
            stroke_dasharray: Vec::new(),
            stroke_dashoffset: 0.0,
            color: None,
            visible: true,
        }
    }
}

#[derive(Debug, Clone)]
struct SvgShape {
    path: Path,
    transform: Transform2D,
    fill: SvgPaint,
    fill_opacity: f32,
    fill_rule: FillRule,
    stroke: SvgPaint,
    stroke_opacity: f32,
    stroke_style: StrokeStyle,
    opacity: f32,
    /// Subtree `color` override for `currentColor`; `None` uses the view environment's foreground.
    color_override: Option<Color>,
}

#[derive(Debug, Clone)]
enum SvgNode {
    Shape(SvgShape),
    Group {
        opacity: f32,
        children: Vec<SvgNode>,
    },
}

/// A parsed, immutable SVG vector document ready to render sharply at any size and DPI.
#[derive(Debug, Clone)]
pub struct SvgDocument {
    size: Size,
    view_box: Rect,
    aspect_ratio: PreserveAspectRatio,
    gradients: HashMap<String, SvgGradient>,
    nodes: Vec<SvgNode>,
}

impl SvgDocument {
    /// Parses SVG markup from UTF-8 text.
    ///
    /// Enforces strict size, nesting depth, element, and numeric limits; returns an [`Error`] on
    /// malformed input and never panics.
    pub fn parse(svg: &str) -> Result<Self, Error> {
        let root = parse_xml(svg)?;
        if root.name != "svg" {
            return Err(Error::usage(format!(
                "Svg: expected root <svg> element, found <{}>",
                root.name
            )));
        }

        let view_box_attr = root.attr("viewBox").and_then(parse_view_box);
        let width_attr = root.attr("width").and_then(|v| parse_length(v, None));
        let height_attr = root.attr("height").and_then(|v| parse_length(v, None));
        let aspect_ratio = root
            .attr("preserveAspectRatio")
            .map(parse_preserve_aspect_ratio)
            .unwrap_or_default();

        let mut raw_gradients = HashMap::new();
        collect_gradients(&root, &mut raw_gradients);
        let gradients = resolve_gradients(&raw_gradients);

        let mut root_style = InheritedStyle::default();
        let root_opacity = apply_style_attributes(&root, &mut root_style);
        let root_display_none = is_display_none(&root);

        let mut nodes = Vec::new();
        if !root_display_none && root_opacity > 0.0 {
            for child in &root.children {
                collect_nodes(child, &root_style, Transform2D::IDENTITY, &mut nodes);
            }
            if root_opacity < 1.0 && !nodes.is_empty() {
                nodes = vec![SvgNode::Group {
                    opacity: root_opacity,
                    children: nodes,
                }];
            }
        }

        let (size, view_box) = resolve_viewport(width_attr, height_attr, view_box_attr, &nodes);

        Ok(Self {
            size,
            view_box,
            aspect_ratio,
            gradients,
            nodes,
        })
    }

    /// Parses SVG markup from raw UTF-8 bytes.
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| Error::usage("Svg: input is not valid UTF-8"))?;
        Self::parse(text)
    }

    /// The document's natural size in logical points.
    pub fn size(&self) -> Size {
        self.size
    }

    /// The document's `viewBox` in SVG user coordinates.
    pub fn view_box(&self) -> Rect {
        self.view_box
    }

    /// Builds GPU drawing commands for this document fitted into `frame` at display `scale`,
    /// resolving `currentColor` against `current_color`.
    pub fn commands_in(
        &self,
        frame: Rect,
        current_color: Color,
        scale: f32,
        content_mode: Option<ContentMode>,
    ) -> Vec<Command> {
        if frame.is_empty() || self.view_box.is_empty() || self.nodes.is_empty() {
            return Vec::new();
        }

        let (view_transform, clips) = self.viewport_transform(frame, content_mode);
        let mut commands = Vec::new();

        for node in &self.nodes {
            self.emit_node(node, view_transform, current_color, scale, &mut commands);
        }

        if clips && !commands.is_empty() {
            return vec![Command::Clip(Clip {
                rect: frame,
                radii: CornerRadii::default(),
                children: commands,
            })];
        }

        commands
    }

    fn viewport_transform(
        &self,
        frame: Rect,
        content_mode: Option<ContentMode>,
    ) -> (Transform2D, bool) {
        let vb = self.view_box;
        let sx = frame.width / vb.width;
        let sy = frame.height / vb.height;

        let aspect = match content_mode {
            Some(ContentMode::Fit) => PreserveAspectRatio::Meet(AspectAlign::Mid, AspectAlign::Mid),
            Some(ContentMode::Fill) => {
                PreserveAspectRatio::Slice(AspectAlign::Mid, AspectAlign::Mid)
            }
            None => self.aspect_ratio,
        };

        match aspect {
            PreserveAspectRatio::None => (
                Transform2D::from_matrix(
                    sx,
                    0.0,
                    0.0,
                    sy,
                    frame.x - vb.x * sx,
                    frame.y - vb.y * sy,
                ),
                false,
            ),
            PreserveAspectRatio::Meet(ax, ay) => {
                let s = sx.min(sy);
                let ox = frame.x + ax.fraction() * (frame.width - vb.width * s) - vb.x * s;
                let oy = frame.y + ay.fraction() * (frame.height - vb.height * s) - vb.y * s;
                (Transform2D::from_matrix(s, 0.0, 0.0, s, ox, oy), false)
            }
            PreserveAspectRatio::Slice(ax, ay) => {
                let s = sx.max(sy);
                let ox = frame.x + ax.fraction() * (frame.width - vb.width * s) - vb.x * s;
                let oy = frame.y + ay.fraction() * (frame.height - vb.height * s) - vb.y * s;
                (Transform2D::from_matrix(s, 0.0, 0.0, s, ox, oy), true)
            }
        }
    }

    fn emit_node(
        &self,
        node: &SvgNode,
        view_transform: Transform2D,
        current_color: Color,
        scale: f32,
        out: &mut Vec<Command>,
    ) {
        match node {
            SvgNode::Shape(shape) => {
                self.emit_shape(shape, view_transform, current_color, scale, out);
            }
            SvgNode::Group { opacity, children } => {
                let opacity = opacity.clamp(0.0, 1.0);
                if opacity <= 0.0 {
                    return;
                }
                if opacity >= 1.0 {
                    for child in children {
                        self.emit_node(child, view_transform, current_color, scale, out);
                    }
                    return;
                }

                let mut inner = Vec::new();
                for child in children {
                    self.emit_node(child, view_transform, current_color, scale, &mut inner);
                }
                if inner.is_empty() {
                    return;
                }

                let mut list = crate::graphics::paint::DisplayList::new(scale);
                append_faded(&mut list, inner, opacity);
                out.extend(list.commands);
            }
        }
    }

    fn emit_shape(
        &self,
        shape: &SvgShape,
        view_transform: Transform2D,
        env_current_color: Color,
        scale: f32,
        out: &mut Vec<Command>,
    ) {
        let opacity = shape.opacity.clamp(0.0, 1.0);
        if opacity <= 0.0 || shape.path.is_empty() {
            return;
        }

        let current_color = shape.color_override.unwrap_or(env_current_color);
        let total = shape.transform.then(view_transform);
        if !total.is_finite() {
            return;
        }

        let world_path = shape.path.transform(total);
        let local_bounds = shape.path.bounds();
        let world_bounds = world_path.bounds();

        // Fill pass.
        if let Some(fill_style) = self.resolve_paint(
            &shape.fill,
            current_color,
            (shape.fill_opacity * opacity).clamp(0.0, 1.0),
            local_bounds,
            world_bounds,
            total,
        ) && !is_clear(&fill_style)
            && let Some(cmd) = fill_command(
                &world_path,
                fill_style,
                shape.fill_rule,
                Point::default(),
                scale,
            )
        {
            out.push(cmd);
        }

        // Stroke pass: stroke in local coordinates and transform the resulting outline so
        // non-uniform scales and skews match SVG geometry accurately.
        if !matches!(shape.stroke, SvgPaint::None)
            && shape.stroke_style.width > 0.0
            && shape.stroke_opacity * opacity > 0.0
        {
            let axis_scale = (total.a.hypot(total.b).max(total.c.hypot(total.d))).max(1e-3);
            let local_tol = (FLATTEN_TOLERANCE / (scale.max(0.25) * axis_scale)).clamp(1e-4, 2.0);
            let stroked_local = shape.path.stroked(&shape.stroke_style, local_tol);
            if !stroked_local.is_empty() {
                let stroked_world = stroked_local.transform(total);
                let stroke_bounds = stroked_world.bounds();
                if let Some(stroke_style) = self.resolve_paint(
                    &shape.stroke,
                    current_color,
                    (shape.stroke_opacity * opacity).clamp(0.0, 1.0),
                    local_bounds,
                    stroke_bounds,
                    total,
                ) && !is_clear(&stroke_style)
                    && let Some(cmd) = fill_command(
                        &stroked_world,
                        stroke_style,
                        FillRule::NonZero,
                        Point::default(),
                        scale,
                    )
                {
                    out.push(cmd);
                }
            }
        }
    }

    fn resolve_paint(
        &self,
        paint: &SvgPaint,
        current_color: Color,
        opacity: f32,
        local_bounds: Rect,
        world_bounds: Rect,
        total_transform: Transform2D,
    ) -> Option<ShapeStyle> {
        if opacity <= 0.0 {
            return None;
        }
        match paint {
            SvgPaint::None => None,
            SvgPaint::CurrentColor => Some(ShapeStyle::Color(current_color.with_opacity(opacity))),
            SvgPaint::Color(color) => Some(ShapeStyle::Color(color.with_opacity(opacity))),
            SvgPaint::Url(id) => {
                let gradient = self.gradients.get(id)?;
                self.resolve_gradient(
                    gradient,
                    current_color,
                    opacity,
                    local_bounds,
                    world_bounds,
                    total_transform,
                )
            }
        }
    }

    fn resolve_gradient(
        &self,
        gradient: &SvgGradient,
        current_color: Color,
        opacity: f32,
        local_bounds: Rect,
        world_bounds: Rect,
        total_transform: Transform2D,
    ) -> Option<ShapeStyle> {
        if gradient.stops.is_empty() || world_bounds.is_empty() {
            return None;
        }

        let stops = Stops(
            gradient
                .stops
                .iter()
                .map(|stop| {
                    let base = match stop.color {
                        StopColor::CurrentColor => current_color,
                        StopColor::Color(c) => c,
                    };
                    GradientStop::new(base.with_opacity(stop.opacity * opacity), stop.offset)
                })
                .collect(),
        );

        let grad_to_world = match gradient.units {
            GradientUnits::ObjectBoundingBox => {
                let bbox_transform = Transform2D::from_matrix(
                    local_bounds.width,
                    0.0,
                    0.0,
                    local_bounds.height,
                    local_bounds.x,
                    local_bounds.y,
                );
                gradient
                    .transform
                    .then(bbox_transform)
                    .then(total_transform)
            }
            GradientUnits::UserSpaceOnUse => gradient.transform.then(total_transform),
        };

        let to_unit = |pt: Point| -> UnitPoint {
            let world = grad_to_world.apply_point(pt);
            UnitPoint::new(
                (world.x - world_bounds.x) / world_bounds.width,
                (world.y - world_bounds.y) / world_bounds.height,
            )
        };

        match gradient.kind {
            ResolvedGradientKind::Linear { x1, y1, x2, y2 } => {
                Some(ShapeStyle::Linear(LinearGradient::new(
                    stops,
                    to_unit(Point::new(x1, y1)),
                    to_unit(Point::new(x2, y2)),
                )))
            }
            ResolvedGradientKind::Radial { cx, cy, r } => {
                let center_pt = Point::new(cx, cy);
                let center = to_unit(center_pt);
                let world_center = grad_to_world.apply_point(center_pt);
                let edge_x = grad_to_world.apply_point(Point::new(cx + r, cy));
                let edge_y = grad_to_world.apply_point(Point::new(cx, cy + r));
                let rx = (edge_x.x - world_center.x).hypot(edge_x.y - world_center.y);
                let ry = (edge_y.x - world_center.x).hypot(edge_y.y - world_center.y);
                let radius = ((rx + ry) * 0.5).max(1e-4);

                Some(ShapeStyle::Radial(RadialGradient::new(
                    stops, center, 0.0, radius,
                )))
            }
        }
    }
}

fn resolve_viewport(
    width: Option<f32>,
    height: Option<f32>,
    view_box: Option<Rect>,
    nodes: &[SvgNode],
) -> (Size, Rect) {
    match (width, height, view_box) {
        (Some(w), Some(h), Some(vb)) => (Size::new(w, h), vb),
        (Some(w), Some(h), None) => (Size::new(w, h), Rect::new(0.0, 0.0, w, h)),
        (Some(w), None, Some(vb)) => {
            let h = w * (vb.height / vb.width);
            (Size::new(w, h), vb)
        }
        (None, Some(h), Some(vb)) => {
            let w = h * (vb.width / vb.height);
            (Size::new(w, h), vb)
        }
        (None, None, Some(vb)) => (Size::new(vb.width, vb.height), vb),
        (Some(w), None, None) => (Size::new(w, w), Rect::new(0.0, 0.0, w, w)),
        (None, Some(h), None) => (Size::new(h, h), Rect::new(0.0, 0.0, h, h)),
        (None, None, None) => {
            let bounds = nodes_bounds(nodes).filter(|b| !b.is_empty());
            match bounds {
                Some(b) => (b.size(), b),
                None => (
                    DEFAULT_SIZE,
                    Rect::new(0.0, 0.0, DEFAULT_SIZE.width, DEFAULT_SIZE.height),
                ),
            }
        }
    }
}

fn nodes_bounds(nodes: &[SvgNode]) -> Option<Rect> {
    let mut bounds: Option<Rect> = None;
    for node in nodes {
        let next = match node {
            SvgNode::Shape(shape) => {
                let b = shape.path.transform(shape.transform).bounds();
                (!b.is_empty()).then_some(b)
            }
            SvgNode::Group { children, .. } => nodes_bounds(children),
        };
        if let Some(rect) = next {
            bounds = Some(bounds.map_or(rect, |acc| acc.union(rect)));
        }
    }
    bounds
}

fn collect_gradients(elem: &XmlElement, out: &mut HashMap<String, RawGradient>) {
    if out.len() >= MAX_DEFS {
        return;
    }

    match elem.name.as_str() {
        "linearGradient" | "radialGradient" => {
            if let Some(id) = elem.attr("id").map(str::trim).filter(|s| !s.is_empty())
                && let Some(grad) = parse_raw_gradient(elem)
            {
                out.insert(id.to_owned(), grad);
            }
            return;
        }
        "title" | "desc" | "metadata" | "script" | "style" => return,
        _ => {}
    }

    for child in &elem.children {
        collect_gradients(child, out);
    }
}

fn parse_raw_gradient(elem: &XmlElement) -> Option<RawGradient> {
    let units = elem.attr("gradientUnits").and_then(|v| match v.trim() {
        "objectBoundingBox" => Some(GradientUnits::ObjectBoundingBox),
        "userSpaceOnUse" => Some(GradientUnits::UserSpaceOnUse),
        _ => None,
    });
    let transform = elem.attr("gradientTransform").and_then(parse_transform);
    let href = elem
        .attr("href")
        .or_else(|| elem.attr("xlink:href"))
        .and_then(|v| v.trim().strip_prefix('#'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let pct_or_num = |name: &str| elem.attr(name).and_then(parse_gradient_coord);

    let kind = match elem.name.as_str() {
        "linearGradient" => GradientKind::Linear {
            x1: pct_or_num("x1"),
            y1: pct_or_num("y1"),
            x2: pct_or_num("x2"),
            y2: pct_or_num("y2"),
        },
        "radialGradient" => GradientKind::Radial {
            cx: pct_or_num("cx"),
            cy: pct_or_num("cy"),
            r: pct_or_num("r"),
        },
        _ => return None,
    };

    let mut stops = Vec::new();
    for child in &elem.children {
        if child.name == "stop"
            && stops.len() < MAX_STOPS
            && let Some(stop) = parse_stop(child)
        {
            stops.push(stop);
        }
    }

    Some(RawGradient {
        kind,
        units,
        transform,
        stops,
        href,
    })
}

fn parse_stop(elem: &XmlElement) -> Option<SvgStop> {
    let offset = elem
        .attr("offset")
        .and_then(parse_gradient_coord)
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);

    let mut color = StopColor::Color(Color::BLACK);
    let mut opacity = 1.0_f32;

    if let Some(raw) = elem.attr("stop-color") {
        apply_stop_color(raw, &mut color);
    }
    if let Some(raw) = elem.attr("stop-opacity").and_then(parse_alpha_value) {
        opacity = raw;
    }

    if let Some(style) = elem.attr("style") {
        for (prop, val) in iter_style_declarations(style) {
            match prop {
                "stop-color" => apply_stop_color(val, &mut color),
                "stop-opacity" => {
                    if let Some(a) = parse_alpha_value(val) {
                        opacity = a;
                    }
                }
                _ => {}
            }
        }
    }

    Some(SvgStop {
        offset,
        color,
        opacity,
    })
}

fn apply_stop_color(raw: &str, out: &mut StopColor) {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("currentcolor") {
        *out = StopColor::CurrentColor;
    } else if let Some(c) = parse_color(trimmed) {
        *out = StopColor::Color(c);
    }
}

fn resolve_gradients(raw: &HashMap<String, RawGradient>) -> HashMap<String, SvgGradient> {
    let mut resolved = HashMap::new();

    for (id, grad) in raw {
        let mut chain = vec![grad];
        let mut seen = HashSet::new();
        seen.insert(id.as_str());

        let mut cursor = grad.href.as_deref();
        while let Some(target_id) = cursor {
            if !seen.insert(target_id) {
                break;
            }
            if let Some(parent) = raw.get(target_id) {
                chain.push(parent);
                cursor = parent.href.as_deref();
            } else {
                break;
            }
        }

        let units = chain
            .iter()
            .find_map(|g| g.units)
            .unwrap_or(GradientUnits::ObjectBoundingBox);
        let transform = chain
            .iter()
            .find_map(|g| g.transform)
            .unwrap_or(Transform2D::IDENTITY);
        let stops = chain
            .iter()
            .find(|g| !g.stops.is_empty())
            .map(|g| g.stops.clone())
            .unwrap_or_default();

        let kind = match grad.kind {
            GradientKind::Linear { .. } => {
                let pick = |f: fn(&GradientKind) -> Option<f32>, default: f32| {
                    chain.iter().find_map(|g| f(&g.kind)).unwrap_or(default)
                };
                ResolvedGradientKind::Linear {
                    x1: pick(
                        |k| match *k {
                            GradientKind::Linear { x1, .. } => x1,
                            _ => None,
                        },
                        0.0,
                    ),
                    y1: pick(
                        |k| match *k {
                            GradientKind::Linear { y1, .. } => y1,
                            _ => None,
                        },
                        0.0,
                    ),
                    x2: pick(
                        |k| match *k {
                            GradientKind::Linear { x2, .. } => x2,
                            _ => None,
                        },
                        1.0,
                    ),
                    y2: pick(
                        |k| match *k {
                            GradientKind::Linear { y2, .. } => y2,
                            _ => None,
                        },
                        0.0,
                    ),
                }
            }
            GradientKind::Radial { .. } => {
                let pick = |f: fn(&GradientKind) -> Option<f32>, default: f32| {
                    chain.iter().find_map(|g| f(&g.kind)).unwrap_or(default)
                };
                ResolvedGradientKind::Radial {
                    cx: pick(
                        |k| match *k {
                            GradientKind::Radial { cx, .. } => cx,
                            _ => None,
                        },
                        0.5,
                    ),
                    cy: pick(
                        |k| match *k {
                            GradientKind::Radial { cy, .. } => cy,
                            _ => None,
                        },
                        0.5,
                    ),
                    r: pick(
                        |k| match *k {
                            GradientKind::Radial { r, .. } => r,
                            _ => None,
                        },
                        0.5,
                    )
                    .max(0.0),
                }
            }
        };

        resolved.insert(
            id.clone(),
            SvgGradient {
                kind,
                units,
                transform,
                stops,
            },
        );
    }

    resolved
}

fn collect_nodes(
    elem: &XmlElement,
    parent_style: &InheritedStyle,
    parent_transform: Transform2D,
    out: &mut Vec<SvgNode>,
) {
    if is_display_none(elem) {
        return;
    }

    match elem.name.as_str() {
        "defs" | "linearGradient" | "radialGradient" | "title" | "desc" | "metadata" | "script"
        | "style" | "clipPath" | "mask" | "filter" => return,
        _ => {}
    }

    let mut style = parent_style.clone();
    let opacity = apply_style_attributes(elem, &mut style);
    if opacity <= 0.0 {
        return;
    }

    let local_transform = elem
        .attr("transform")
        .and_then(parse_transform)
        .unwrap_or(Transform2D::IDENTITY);
    // Child local transform applies first, then parent transform.
    let transform = local_transform.then(parent_transform);
    if !transform.is_finite() {
        return;
    }

    match elem.name.as_str() {
        "g" | "svg" => {
            if opacity < 1.0 {
                let mut children = Vec::new();
                for child in &elem.children {
                    collect_nodes(child, &style, transform, &mut children);
                }
                if !children.is_empty() {
                    out.push(SvgNode::Group { opacity, children });
                }
            } else {
                for child in &elem.children {
                    collect_nodes(child, &style, transform, out);
                }
            }
        }
        "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" => {
            if !style.visible {
                return;
            }
            if let Some(path) = build_shape_path(elem)
                && !path.is_empty()
            {
                out.push(SvgNode::Shape(SvgShape {
                    path,
                    transform,
                    fill: style.fill,
                    fill_opacity: style.fill_opacity,
                    fill_rule: style.fill_rule,
                    stroke: style.stroke,
                    stroke_opacity: style.stroke_opacity,
                    stroke_style: StrokeStyle {
                        width: style.stroke_width,
                        cap: style.stroke_linecap,
                        join: style.stroke_linejoin,
                        miter_limit: style.stroke_miterlimit,
                        dash: style.stroke_dasharray,
                        dash_phase: style.stroke_dashoffset,
                    },
                    opacity,
                    color_override: style.color,
                }));
            }
        }
        _ => {
            for child in &elem.children {
                collect_nodes(child, &style, transform, out);
            }
        }
    }
}

fn build_shape_path(elem: &XmlElement) -> Option<Path> {
    match elem.name.as_str() {
        "path" => {
            let d = elem.attr("d")?;
            Path::svg(d).ok()
        }
        "rect" => {
            let x = elem
                .attr("x")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let y = elem
                .attr("y")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let w = elem.attr("width").and_then(|v| parse_length(v, None))?;
            let h = elem.attr("height").and_then(|v| parse_length(v, None))?;
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let rx_attr = elem.attr("rx").and_then(|v| parse_length(v, None));
            let ry_attr = elem.attr("ry").and_then(|v| parse_length(v, None));
            let (rx, ry) = match (rx_attr, ry_attr) {
                (Some(rx), Some(ry)) => (rx.max(0.0).min(w * 0.5), ry.max(0.0).min(h * 0.5)),
                (Some(rx), None) => {
                    let r = rx.max(0.0);
                    (r.min(w * 0.5), r.min(h * 0.5))
                }
                (None, Some(ry)) => {
                    let r = ry.max(0.0);
                    (r.min(w * 0.5), r.min(h * 0.5))
                }
                (None, None) => (0.0, 0.0),
            };
            let mut path = Path::new();
            if rx <= 0.0 || ry <= 0.0 {
                path.add_rect(Rect::new(x, y, w, h));
            } else if (rx - ry).abs() <= 1e-4 {
                path.add_rounded_rect(Rect::new(x, y, w, h), rx);
            } else {
                add_elliptical_rounded_rect(&mut path, Rect::new(x, y, w, h), rx, ry);
            }
            Some(path)
        }
        "circle" => {
            let cx = elem
                .attr("cx")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let cy = elem
                .attr("cy")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let r = elem.attr("r").and_then(|v| parse_length(v, None))?;
            if r <= 0.0 {
                return None;
            }
            let mut path = Path::new();
            path.add_circle(Point::new(cx, cy), r);
            Some(path)
        }
        "ellipse" => {
            let cx = elem
                .attr("cx")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let cy = elem
                .attr("cy")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let rx = elem.attr("rx").and_then(|v| parse_length(v, None))?;
            let ry = elem.attr("ry").and_then(|v| parse_length(v, None))?;
            if rx <= 0.0 || ry <= 0.0 {
                return None;
            }
            let mut path = Path::new();
            path.add_ellipse(Rect::new(cx - rx, cy - ry, rx * 2.0, ry * 2.0));
            Some(path)
        }
        "line" => {
            let x1 = elem
                .attr("x1")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let y1 = elem
                .attr("y1")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let x2 = elem
                .attr("x2")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let y2 = elem
                .attr("y2")
                .and_then(|v| parse_length(v, None))
                .unwrap_or(0.0);
            let mut path = Path::new();
            path.move_to(Point::new(x1, y1)).line_to(Point::new(x2, y2));
            Some(path)
        }
        "polyline" | "polygon" => {
            let pts = parse_number_list(elem.attr("points")?)?;
            let count = (pts.len() / 2).min(MAX_POINTS);
            if count < 2 {
                return None;
            }
            let mut path = Path::new();
            path.move_to(Point::new(pts[0], pts[1]));
            for pair in pts[2..count * 2].chunks_exact(2) {
                path.line_to(Point::new(pair[0], pair[1]));
            }
            if elem.name == "polygon" {
                path.close();
            }
            Some(path)
        }
        _ => None,
    }
}

fn add_elliptical_rounded_rect(path: &mut Path, rect: Rect, rx: f32, ry: f32) {
    const KAPPA: f32 = 0.552_284_8;
    let (x0, y0, x1, y1) = (rect.min_x(), rect.min_y(), rect.max_x(), rect.max_y());
    let (kx, ky) = (rx * (1.0 - KAPPA), ry * (1.0 - KAPPA));
    let p = Point::new;

    path.move_to(p(x0 + rx, y0))
        .line_to(p(x1 - rx, y0))
        .cubic_to(p(x1 - kx, y0), p(x1, y0 + ky), p(x1, y0 + ry))
        .line_to(p(x1, y1 - ry))
        .cubic_to(p(x1, y1 - ky), p(x1 - kx, y1), p(x1 - rx, y1))
        .line_to(p(x0 + rx, y1))
        .cubic_to(p(x0 + kx, y1), p(x0, y1 - ky), p(x0, y1 - ry))
        .line_to(p(x0, y0 + ry))
        .cubic_to(p(x0, y0 + ky), p(x0 + kx, y0), p(x0 + rx, y0))
        .close();
}

fn is_display_none(elem: &XmlElement) -> bool {
    if elem
        .attr("display")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("none"))
    {
        return true;
    }
    if let Some(style) = elem.attr("style") {
        for (prop, val) in iter_style_declarations(style) {
            if prop == "display" {
                return val.trim().eq_ignore_ascii_case("none");
            }
        }
    }
    false
}

/// Applies presentation attributes and inline `style="..."` declarations to `style`, returning the
/// element's own `opacity` (default 1.0).
fn apply_style_attributes(elem: &XmlElement, style: &mut InheritedStyle) -> f32 {
    let mut opacity = 1.0_f32;

    for (name, value) in &elem.attributes {
        if name != "style" {
            apply_presentation_prop(name, value, style, &mut opacity);
        }
    }

    if let Some(inline) = elem.attr("style") {
        for (prop, val) in iter_style_declarations(inline) {
            apply_presentation_prop(prop, val, style, &mut opacity);
        }
    }

    opacity
}

fn apply_presentation_prop(name: &str, value: &str, style: &mut InheritedStyle, opacity: &mut f32) {
    let val = value.trim();
    if val.is_empty() || val.eq_ignore_ascii_case("inherit") {
        return;
    }

    match name {
        "fill" => {
            if let Some(paint) = parse_paint(val) {
                style.fill = paint;
            }
        }
        "stroke" => {
            if let Some(paint) = parse_paint(val) {
                style.stroke = paint;
            }
        }
        "fill-opacity" => {
            if let Some(a) = parse_alpha_value(val) {
                style.fill_opacity = a;
            }
        }
        "stroke-opacity" => {
            if let Some(a) = parse_alpha_value(val) {
                style.stroke_opacity = a;
            }
        }
        "opacity" => {
            if let Some(a) = parse_alpha_value(val) {
                *opacity = a;
            }
        }
        "stroke-width" => {
            if let Some(w) = parse_length(val, None) {
                style.stroke_width = w.max(0.0);
            }
        }
        "stroke-linecap" => match val.to_ascii_lowercase().as_str() {
            "butt" => style.stroke_linecap = LineCap::Butt,
            "round" => style.stroke_linecap = LineCap::Round,
            "square" => style.stroke_linecap = LineCap::Square,
            _ => {}
        },
        "stroke-linejoin" => match val.to_ascii_lowercase().as_str() {
            "miter" => style.stroke_linejoin = LineJoin::Miter,
            "round" => style.stroke_linejoin = LineJoin::Round,
            "bevel" => style.stroke_linejoin = LineJoin::Bevel,
            _ => {}
        },
        "stroke-miterlimit" => {
            if let Some(m) = parse_finite(val) {
                style.stroke_miterlimit = m.max(1.0);
            }
        }
        "stroke-dasharray" => {
            if val.eq_ignore_ascii_case("none") {
                style.stroke_dasharray.clear();
            } else if let Some(nums) = parse_number_list(val) {
                style.stroke_dasharray = nums
                    .into_iter()
                    .take(MAX_DASH_SEGMENTS)
                    .map(|n| n.max(0.0))
                    .collect();
            }
        }
        "stroke-dashoffset" => {
            if let Some(offset) = parse_length(val, None) {
                style.stroke_dashoffset = offset;
            }
        }
        "fill-rule" => match val.to_ascii_lowercase().as_str() {
            "nonzero" => style.fill_rule = FillRule::NonZero,
            "evenodd" => style.fill_rule = FillRule::EvenOdd,
            _ => {}
        },
        "color" => {
            if let Some(c) = parse_color(val) {
                style.color = Some(c);
            }
        }
        "visibility" => match val.to_ascii_lowercase().as_str() {
            "visible" => style.visible = true,
            "hidden" | "collapse" => style.visible = false,
            _ => {}
        },
        _ => {}
    }
}

fn iter_style_declarations(style: &str) -> impl Iterator<Item = (&str, &str)> {
    style.split(';').filter_map(|decl| {
        let (prop, val) = decl.split_once(':')?;
        let prop = prop.trim();
        let val = val.trim();
        (!prop.is_empty() && !val.is_empty()).then_some((prop, val))
    })
}

fn parse_view_box(raw: &str) -> Option<Rect> {
    let nums = parse_number_list(raw)?;
    let [x, y, w, h] = nums.as_slice() else {
        return None;
    };
    if *w > 0.0 && *h > 0.0 {
        Some(Rect::new(*x, *y, *w, *h))
    } else {
        None
    }
}

fn parse_preserve_aspect_ratio(raw: &str) -> PreserveAspectRatio {
    let mut parts = raw.split_ascii_whitespace();
    let mut first = match parts.next() {
        Some(token) => token,
        None => return PreserveAspectRatio::default(),
    };
    if first == "defer" {
        first = match parts.next() {
            Some(token) => token,
            None => return PreserveAspectRatio::default(),
        };
    }
    if first == "none" {
        return PreserveAspectRatio::None;
    }

    let (ax, ay) = match first {
        "xMinYMin" => (AspectAlign::Min, AspectAlign::Min),
        "xMidYMin" => (AspectAlign::Mid, AspectAlign::Min),
        "xMaxYMin" => (AspectAlign::Max, AspectAlign::Min),
        "xMinYMid" => (AspectAlign::Min, AspectAlign::Mid),
        "xMidYMid" => (AspectAlign::Mid, AspectAlign::Mid),
        "xMaxYMid" => (AspectAlign::Max, AspectAlign::Mid),
        "xMinYMax" => (AspectAlign::Min, AspectAlign::Max),
        "xMidYMax" => (AspectAlign::Mid, AspectAlign::Max),
        "xMaxYMax" => (AspectAlign::Max, AspectAlign::Max),
        _ => return PreserveAspectRatio::default(),
    };

    match parts.next() {
        Some("slice") => PreserveAspectRatio::Slice(ax, ay),
        _ => PreserveAspectRatio::Meet(ax, ay),
    }
}

fn parse_finite(raw: &str) -> Option<f32> {
    let v = raw.trim().parse::<f32>().ok()?;
    (v.is_finite() && v.abs() <= MAX_COORD).then_some(v)
}

fn parse_alpha_value(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    if let Some(pct) = trimmed.strip_suffix('%') {
        let v = parse_finite(pct)?;
        Some((v / 100.0).clamp(0.0, 1.0))
    } else {
        let v = parse_finite(trimmed)?;
        Some(v.clamp(0.0, 1.0))
    }
}

fn parse_gradient_coord(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    if let Some(pct) = trimmed.strip_suffix('%') {
        parse_finite(pct).map(|v| v / 100.0)
    } else {
        parse_finite(trimmed)
    }
}

fn parse_length(raw: &str, reference: Option<f32>) -> Option<f32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(pct) = trimmed.strip_suffix('%') {
        let base = reference?;
        return parse_finite(pct).map(|v| base * v / 100.0);
    }

    let (num_str, factor) = if let Some(s) = trimmed.strip_suffix("px") {
        (s, 1.0)
    } else if let Some(s) = trimmed.strip_suffix("pt") {
        (s, 96.0 / 72.0)
    } else if let Some(s) = trimmed.strip_suffix("em") {
        (s, 16.0)
    } else if let Some(s) = trimmed.strip_suffix("rem") {
        (s, 16.0)
    } else if let Some(s) = trimmed.strip_suffix("pc") {
        (s, 16.0)
    } else if let Some(s) = trimmed.strip_suffix("in") {
        (s, 96.0)
    } else if let Some(s) = trimmed.strip_suffix("cm") {
        (s, 96.0 / 2.54)
    } else if let Some(s) = trimmed.strip_suffix("mm") {
        (s, 96.0 / 25.4)
    } else {
        (trimmed, 1.0)
    };

    let v = parse_finite(num_str)? * factor;
    (v.is_finite() && v.abs() <= MAX_COORD).then_some(v)
}

/// Ensures `draw_bounds` is referenced cleanly when debugging or inspecting SVG layers.
#[allow(dead_code)]
fn _keep_draw_bounds(commands: &[Command]) -> Option<Rect> {
    draw_bounds(commands)
}

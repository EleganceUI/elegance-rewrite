//! What a frame is drawn from: the commands that elements add, in painter's order, and the helpers
//! that move, measure and fade them.

use elg_geometry::{CornerRadii, Point, Rect, Transform2D};
use elg_paint::{BlendMode, Color, ColorMatrix, LayerTransform, Shadow, ShapeStyle, UnitPoint};
use elg_render::display::{
    BoxShadowCommand, Clip, Command, InnerShadowCommand, Layer, PathCommand,
};

/// The commands of one frame, in logical points, and what is known about them while they are made.
#[derive(Debug, Clone, Default)]
pub struct DisplayList {
    /// Pixels to a point.
    pub scale: f32,
    pub commands: Vec<Command>,
    /// Something is mid-animation: the window needs another frame.
    pub animating: bool,
    /// When the window needs a frame next, as of a caret that blinks, though nothing else changes.
    pub wake_at: Option<f64>,
    /// The focus rings that are still to be drawn: only the views around one know where it ends.
    rings: Vec<HeldRing>,
    /// How many rings were held in this list so far.
    held: u64,
}

/// The ring of a view that has focus, on its way out through the views around it. A view that cuts what is in it, as
/// a card with round corners or a scroll view does, would cut the ring of a view at its edge too, though there is room
/// for it. So a ring is not drawn with its view: it is drawn after the outermost one of them, and each cuts it only as
/// far outside as the ring goes around its own view.
#[derive(Debug, Clone)]
struct HeldRing {
    /// Its place among all that were held in the list, those that are drawn by now as well.
    number: u64,
    commands: Vec<Command>,
    /// The frame that it is around.
    around: Rect,
    /// What the views on the way leave to be seen of the view that it is around.
    seen: Rect,
    /// How far it goes outside of the frame.
    reach: f32,
    /// What the views on the way leave to be seen of it.
    cut: Option<Rect>,
}

/// A moment in what is drawn into a list.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    /// How many commands there were.
    commands: usize,
    /// How many rings were held until then.
    rings: u64,
}

impl HeldRing {
    fn draw(self, commands: &mut Vec<Command>) {
        let whole = self.around.outset(self.reach);

        match self.cut {
            Some(cut) if cut.intersection(whole) != whole => {
                commands.push(Command::Clip(Clip {
                    rect: cut,
                    radii: CornerRadii::default(),
                    children: self.commands,
                }));
            }
            _ => commands.extend(self.commands),
        }
    }
}

impl DisplayList {
    pub fn new(scale: f32) -> Self {
        Self {
            scale,
            commands: Vec::new(),
            animating: false,
            wake_at: None,
            rings: Vec::new(),
            held: 0,
        }
    }

    /// Asks for a frame at `time`, in seconds; the earliest of the requests counts.
    pub fn wake_at(&mut self, time: f64) {
        self.wake_at = Some(self.wake_at.map_or(time, |earlier| earlier.min(time)));
    }

    /// Takes in what was made known while `other` was painted.
    pub(crate) fn absorb(&mut self, other: &DisplayList) {
        self.animating |= other.animating;

        if let Some(time) = other.wake_at {
            self.wake_at(time);
        }
    }

    /// Holds the ring that `commands` draw around the frame `around`, up to `reach` outside of it, until it is outside
    /// of what would cut it.
    pub(crate) fn hold_ring(&mut self, commands: Vec<Command>, around: Rect, reach: f32) {
        self.hold(HeldRing {
            number: 0,
            commands,
            around,
            seen: around,
            // One that is inside of its view goes nowhere outside of it.
            reach: reach.max(0.0),
            cut: None,
        });
    }

    fn hold(&mut self, mut ring: HeldRing) {
        ring.number = self.held;
        self.held += 1;
        self.rings.push(ring);
    }

    /// Draws all the rings that are held here, in front of what is drawn so far: what comes next is in front of them,
    /// or changes what is drawn here as a whole.
    pub(crate) fn draw_rings(&mut self) {
        for ring in std::mem::take(&mut self.rings) {
            ring.draw(&mut self.commands);
        }
    }

    /// Draws the rings that are held since `begin`, in front of what is drawn so far.
    pub(crate) fn draw_rings_since(&mut self, begin: Mark) {
        for ring in self.rings_where(|ring| ring.number >= begin.rings) {
            ring.draw(&mut self.commands);
        }
    }

    /// Takes the rings out that are meant.
    fn rings_where(&mut self, is_meant: impl Fn(&HeldRing) -> bool) -> Vec<HeldRing> {
        self.rings.extract_if(.., |ring| is_meant(ring)).collect()
    }

    /// This moment, for [`draw_rings_behind`](Self::draw_rings_behind).
    pub(crate) fn mark(&self) -> Mark {
        Mark {
            commands: self.commands.len(),
            rings: self.held,
        }
    }

    /// Draws the rings of views that what is drawn since `mark` covers: behind that. An element says this about its own
    /// children, of which the first began at `begin`. The rings held before are of views that are somewhere before the
    /// element, and it covers those as a whole, with what it drew first as well.
    pub(crate) fn draw_rings_behind(&mut self, begin: Mark, mark: Mark) {
        let from = mark.commands;

        if self.rings.is_empty() || from == self.commands.len() {
            return;
        }

        let Some(front) = draw_bounds(&self.commands[from..]) else {
            return;
        };
        let behind = self.rings_where(|ring| {
            (begin.rings..mark.rings).contains(&ring.number) && ring.seen.intersects(front)
        });
        let mut commands = Vec::new();

        for ring in behind {
            ring.draw(&mut commands);
        }

        self.commands.splice(from..from, commands);
    }

    /// Takes over the rings that are held in `inside`, which is drawn moved by `moved` and cut to `clip`.
    pub(crate) fn hold_rings_of(&mut self, inside: &mut DisplayList, clip: Rect, moved: Point) {
        for mut ring in inside.rings.drain(..) {
            translate(&mut ring.commands, moved.x, moved.y);

            ring.around = ring.around.translated(moved.x, moved.y);

            // The ring goes with its view: none is left where nothing of the view is.
            let seen = ring.seen.translated(moved.x, moved.y);

            if !seen.intersects(clip) {
                continue;
            }

            ring.seen = seen.intersection(clip);

            let room = clip.outset(ring.reach);

            ring.cut = Some(match ring.cut {
                Some(cut) => cut.translated(moved.x, moved.y).intersection(room),
                None => room,
            });
            self.hold(ring);
        }
    }

    /// Takes over the rings that are held in `inside`, which is drawn as it is, moved by `moved`.
    pub(crate) fn pass_rings_of(&mut self, inside: &mut DisplayList, moved: Point) {
        for mut ring in inside.rings.drain(..) {
            translate(&mut ring.commands, moved.x, moved.y);

            ring.around = ring.around.translated(moved.x, moved.y);
            ring.seen = ring.seen.translated(moved.x, moved.y);
            ring.cut = ring.cut.map(|cut| cut.translated(moved.x, moved.y));
            self.hold(ring);
        }
    }

    /// An empty list for something that is drawn on its own first: it draws at the same scale.
    pub(crate) fn scratch(&self) -> Self {
        Self::new(self.scale)
    }
}

/// The corners of the shape that `commands` draw across `frame`: of its background, or of what it is cut to. None where
/// they draw no such shape.
pub(crate) fn corners_of(commands: &[Command], frame: Rect) -> Option<CornerRadii> {
    let fits = |rect: &Rect| {
        (rect.x - frame.x).abs() < 0.5
            && (rect.y - frame.y).abs() < 0.5
            && (rect.width - frame.width).abs() < 0.5
            && (rect.height - frame.height).abs() < 0.5
    };

    commands.iter().find_map(|command| match command {
        Command::Rect(c) if fits(&c.rect) => Some(c.radii),
        Command::Clip(c) if fits(&c.rect) && c.radii != CornerRadii::default() => Some(c.radii),
        Command::Clip(c) => corners_of(&c.children, frame),
        Command::Layer(c) if c.transform.is_none() => corners_of(&c.children, frame),
        _ => None,
    })
}

/// Whether nothing of the style can be seen.
pub(crate) fn is_clear(style: &ShapeStyle) -> bool {
    match style {
        ShapeStyle::Color(color) => color.a <= 0.0,
        ShapeStyle::Linear(g) => g.stops.0.iter().all(|stop| stop.color.a <= 0.0),
        ShapeStyle::Radial(g) => g.stops.0.iter().all(|stop| stop.color.a <= 0.0),
        ShapeStyle::Elliptical(g) => g.stops.0.iter().all(|stop| stop.color.a <= 0.0),
        ShapeStyle::Angular(g) => g.stops.0.iter().all(|stop| stop.color.a <= 0.0),
        // What shows through is not faded or counted as nothing.
        ShapeStyle::Backdrop(_) => false,
    }
}

/// The style with each of its colours changed by `change`. A backdrop has none.
fn map_colors(style: &ShapeStyle, change: impl Fn(Color) -> Color) -> Option<ShapeStyle> {
    let stops = |stops: &elg_paint::Stops| {
        elg_paint::Stops(
            stops
                .0
                .iter()
                .map(|stop| elg_paint::GradientStop::new(change(stop.color), stop.location))
                .collect(),
        )
    };

    Some(match style {
        ShapeStyle::Color(color) => ShapeStyle::Color(change(*color)),
        ShapeStyle::Linear(g) => ShapeStyle::Linear(elg_paint::LinearGradient {
            stops: stops(&g.stops),
            ..g.clone()
        }),
        ShapeStyle::Radial(g) => ShapeStyle::Radial(elg_paint::RadialGradient {
            stops: stops(&g.stops),
            ..g.clone()
        }),
        ShapeStyle::Elliptical(g) => ShapeStyle::Elliptical(elg_paint::EllipticalGradient {
            stops: stops(&g.stops),
            ..g.clone()
        }),
        ShapeStyle::Angular(g) => ShapeStyle::Angular(elg_paint::AngularGradient {
            stops: stops(&g.stops),
            ..g.clone()
        }),
        ShapeStyle::Backdrop(_) => return None,
    })
}

/// The style with its opacity multiplied by `opacity`. A backdrop does not fade.
pub(crate) fn with_opacity(style: &ShapeStyle, opacity: f32) -> ShapeStyle {
    map_colors(style, |color| color.with_opacity(opacity)).unwrap_or_else(|| style.clone())
}

/// The style passed through a colour filter, when that can be done on its colours alone: not for
/// a backdrop, which is what is behind the view.
pub(crate) fn filtered(style: &ShapeStyle, matrix: &ColorMatrix) -> Option<ShapeStyle> {
    map_colors(style, |color| matrix.apply(color))
}

/// Moves the commands by `(dx, dy)`.
pub(crate) fn translate(commands: &mut [Command], dx: f32, dy: f32) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }

    for command in commands {
        match command {
            Command::Rect(c) => c.rect = c.rect.translated(dx, dy),
            Command::Glyphs(c) => {
                for glyph in &mut c.glyphs {
                    glyph.x += dx;
                    glyph.y += dy;
                }

                c.bounds = c.bounds.translated(dx, dy);
            }
            Command::BoxShadow(c) => c.rect = c.rect.translated(dx, dy),
            Command::InnerShadow(c) => c.rect = c.rect.translated(dx, dy),
            Command::Path(c) => {
                c.offset.x += dx;
                c.offset.y += dy;
            }
            Command::Image(c) => c.rect = c.rect.translated(dx, dy),
            Command::Video(c) => c.rect = c.rect.translated(dx, dy),
            Command::Clip(c) => {
                c.rect = c.rect.translated(dx, dy);
                translate(&mut c.children, dx, dy);
            }
            // The content stays where it was laid out, and is drawn away from there by the offset.
            Command::Scroll(c) => {
                c.viewport = c.viewport.translated(dx, dy);
                c.offset.x -= dx;
                c.offset.y -= dy;
            }
            Command::Layer(layer) => {
                layer.bounds = layer.bounds.translated(dx, dy);

                if let Some(transform) = &mut layer.transform {
                    transform.pivot.x += dx;
                    transform.pivot.y += dy;
                }

                if let Some(mask) = &mut layer.mask {
                    translate(mask, dx, dy);
                }

                translate(&mut layer.children, dx, dy);
            }
        }
    }
}

/// Adds `commands` to `list` faded to `opacity` as a group: by changing the colour of a single
/// shape, and in a layer otherwise.
pub(crate) fn append_faded(list: &mut DisplayList, mut commands: Vec<Command>, opacity: f32) {
    if opacity >= 1.0 {
        list.commands.extend(commands);

        return;
    }

    if opacity <= 0.0 || commands.is_empty() {
        return;
    }

    if let [only] = commands.as_mut_slice() {
        match only {
            Command::Rect(rect) => {
                rect.fill = with_opacity(&rect.fill, opacity);
                rect.border = rect.border.with_opacity(opacity);

                list.commands.append(&mut commands);

                return;
            }
            Command::Path(path) => {
                path.fill = with_opacity(&path.fill, opacity);

                list.commands.append(&mut commands);

                return;
            }
            _ => {}
        }
    }

    let Some(bounds) = draw_bounds(&commands) else {
        return;
    };

    list.commands
        .push(Command::Layer(Box::new(elg_render::display::Layer {
            bounds,
            opacity,
            shadow: None,
            inner_shadow: None,
            blur: 0.0,
            blur_opaque: false,
            color_matrix: None,
            blend: elg_paint::BlendMode::Normal,
            transform: None,
            mask: None,
            children: commands,
        })));
}

/// The smallest rectangle that holds what the commands draw, or none if they draw nothing.
pub(crate) fn draw_bounds(commands: &[Command]) -> Option<Rect> {
    let mut bounds: Option<Rect> = None;

    let mut add = |rect: Rect| {
        bounds = Some(bounds.map_or(rect, |b| b.union(rect)));
    };

    for command in commands {
        match command {
            Command::Rect(c) => add(c.rect),
            Command::Glyphs(c) => {
                let stroke = c
                    .stroke
                    .filter(|s| s.color.a > 0.0 && s.width.is_finite() && s.width > 0.0)
                    .map_or(0.0, |s| s.width);
                let mut rect = c.bounds.outset(stroke);

                if let Some(shadow) = c.shadow.filter(|s| s.color.a > 0.0) {
                    let radius = if shadow.radius.is_finite() {
                        shadow.radius.max(0.0)
                    } else {
                        0.0
                    };
                    let dx = if shadow.x.is_finite() { shadow.x } else { 0.0 };
                    let dy = if shadow.y.is_finite() { shadow.y } else { 0.0 };

                    rect = rect.union(rect.translated(dx, dy).outset(2.0 * radius + 1.0));
                }

                add(rect);
            }
            Command::Path(c) => add(path_bounds(c)),
            Command::Image(c) => add(c.rect),
            Command::Video(c) => add(c.rect),
            // As far as it is drawn: four sigma, and a pixel.
            Command::BoxShadow(c) => add(c.rect.outset(2.0 * c.radius + 1.0)),
            Command::InnerShadow(c) => add(c.rect),
            Command::Clip(c) => {
                if let Some(inner) = draw_bounds(&c.children) {
                    add(inner);
                }
            }
            Command::Scroll(c) => add(c.viewport),
            Command::Layer(layer) => {
                let mut rect = layer.bounds.outset(2.0 * layer.blur);

                if let Some(shadow) = &layer.shadow {
                    let moved = layer.bounds.translated(shadow.x, shadow.y);

                    rect = rect.union(moved.outset(2.0 * shadow.radius + 1.0));
                }

                if let Some(transform) = &layer.transform {
                    rect = transformed_bounds(transform, rect);
                }

                add(rect);
            }
        }
    }

    bounds
}

fn path_bounds(path: &PathCommand) -> Rect {
    Rect::new(
        path.offset.x + path.bounds.x * path.scale,
        path.offset.y + path.bounds.y * path.scale,
        path.bounds.width * path.scale,
        path.bounds.height * path.scale,
    )
}

fn transformed_bounds(transform: &elg_paint::LayerTransform, rect: Rect) -> Rect {
    let corners = [
        elg_geometry::Point::new(rect.min_x(), rect.min_y()),
        elg_geometry::Point::new(rect.max_x(), rect.min_y()),
        elg_geometry::Point::new(rect.min_x(), rect.max_y()),
        elg_geometry::Point::new(rect.max_x(), rect.max_y()),
    ];
    let moved = corners.map(|corner| transform.apply(corner));
    let (mut x0, mut y0) = (moved[0].x, moved[0].y);
    let (mut x1, mut y1) = (x0, y0);

    for point in &moved[1..] {
        x0 = x0.min(point.x);
        y0 = y0.min(point.y);
        x1 = x1.max(point.x);
        y1 = y1.max(point.y);
    }

    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Whether the commands have scrolling content, whose own coordinates a scale cannot reach.
pub(crate) fn contains_scroll(commands: &[Command]) -> bool {
    commands.iter().any(|command| match command {
        Command::Scroll(_) => true,
        Command::Clip(c) => contains_scroll(&c.children),
        Command::Layer(layer) => {
            contains_scroll(&layer.children) || layer.mask.as_deref().is_some_and(contains_scroll)
        }
        _ => false,
    })
}

/// Scales what the commands draw by `scale` about `pivot`, in place: geometry, radii, widths and
/// the sizes of text. What has no scroll in it only.
pub(crate) fn scaled(commands: &mut [Command], scale: f32, pivot: Point) {
    let point = |p: Point| {
        Point::new(
            pivot.x + (p.x - pivot.x) * scale,
            pivot.y + (p.y - pivot.y) * scale,
        )
    };
    let rect = |r: Rect| {
        let origin = point(Point::new(r.x, r.y));

        Rect::new(origin.x, origin.y, r.width * scale, r.height * scale)
    };
    let radii = |r: CornerRadii| CornerRadii {
        top_left: r.top_left * scale,
        top_right: r.top_right * scale,
        bottom_right: r.bottom_right * scale,
        bottom_left: r.bottom_left * scale,
    };
    let shadow = |s: &mut elg_paint::Shadow| {
        s.radius *= scale;
        s.x *= scale;
        s.y *= scale;
        s.spread *= scale;
    };

    for command in commands {
        match command {
            Command::Rect(c) => {
                c.rect = rect(c.rect);
                c.radii = radii(c.radii);
                c.border_width *= scale;
            }
            Command::Glyphs(c) => {
                for glyph in &mut c.glyphs {
                    let moved = point(Point::new(glyph.x, glyph.y));

                    glyph.x = moved.x;
                    glyph.y = moved.y;
                }

                c.size *= scale;
                c.bounds = rect(c.bounds);

                if let Some(text_shadow) = &mut c.shadow {
                    text_shadow.radius *= scale;
                    text_shadow.x *= scale;
                    text_shadow.y *= scale;
                }

                if let Some(text_stroke) = &mut c.stroke {
                    text_stroke.width *= scale;
                }
            }
            Command::BoxShadow(c) => {
                c.rect = rect(c.rect);
                c.radii = radii(c.radii);
                c.radius *= scale;
            }
            Command::InnerShadow(c) => {
                c.rect = rect(c.rect);
                c.radii = radii(c.radii);
                c.radius *= scale;
                c.offset = Point::new(c.offset.x * scale, c.offset.y * scale);
                c.spread *= scale;
            }
            Command::Path(c) => {
                c.offset = point(c.offset);
                c.scale *= scale;
            }
            Command::Image(c) => c.rect = rect(c.rect),
            Command::Video(c) => c.rect = rect(c.rect),
            Command::Clip(c) => {
                c.rect = rect(c.rect);
                c.radii = radii(c.radii);

                scaled(&mut c.children, scale, pivot);
            }
            // The content of scrolling is in its own coordinates: callers draw it as a layer.
            Command::Scroll(c) => c.viewport = rect(c.viewport),
            Command::Layer(layer) => {
                layer.bounds = rect(layer.bounds);
                layer.blur *= scale;

                if let Some(layer_shadow) = &mut layer.shadow {
                    shadow(layer_shadow);
                }

                if let Some(layer_shadow) = &mut layer.inner_shadow {
                    shadow(layer_shadow);
                }

                // A uniform scale goes with the layer's own rotation and scale.
                if let Some(transform) = &mut layer.transform {
                    transform.pivot = point(transform.pivot);
                }

                if let Some(mask) = &mut layer.mask {
                    scaled(mask, scale, pivot);
                }

                scaled(&mut layer.children, scale, pivot);
            }
        }
    }
}

/// Visual transform, opacity, blur, shadow, colour-filter, and blend parameters composited onto a
/// painted subtree's display commands.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CompositeEffect {
    pub(crate) offset: Point,
    pub(crate) opacity: f32,
    pub(crate) blur: f32,
    pub(crate) blur_opaque: bool,
    pub(crate) rotation: f32,
    pub(crate) scale_x: f32,
    pub(crate) scale_y: f32,
    pub(crate) skew_x: f32,
    pub(crate) skew_y: f32,
    pub(crate) transform: Transform2D,
    pub(crate) anchor: UnitPoint,
    pub(crate) shadow: Option<Shadow>,
    pub(crate) inner_shadow: Option<Shadow>,
    pub(crate) color_matrix: Option<ColorMatrix>,
    pub(crate) blend: BlendMode,
    pub(crate) compositing_group: bool,
}

impl Default for CompositeEffect {
    fn default() -> Self {
        Self {
            offset: Point::default(),
            opacity: 1.0,
            blur: 0.0,
            blur_opaque: false,
            rotation: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            skew_x: 0.0,
            skew_y: 0.0,
            transform: Transform2D::IDENTITY,
            anchor: UnitPoint::CENTER,
            shadow: None,
            inner_shadow: None,
            color_matrix: None,
            blend: BlendMode::Normal,
            compositing_group: false,
        }
    }
}

impl CompositeEffect {
    /// Combined 2D affine transform of scale, skew, rotation, and any explicit `Transform2D`, or
    /// `None` when all components are identity.
    pub(crate) fn combined_transform(&self) -> Option<Transform2D> {
        if self.rotation == 0.0
            && self.scale_x == 1.0
            && self.scale_y == 1.0
            && self.skew_x == 0.0
            && self.skew_y == 0.0
            && self.transform.is_identity()
        {
            return None;
        }

        let mut matrix = Transform2D::scale(self.scale_x, self.scale_y);

        if self.skew_x != 0.0 || self.skew_y != 0.0 {
            matrix = matrix.skewed(self.skew_x, self.skew_y);
        }

        if self.rotation != 0.0 {
            matrix = matrix.rotated(self.rotation);
        }

        if !self.transform.is_identity() {
            matrix = matrix.then(self.transform);
        }

        Some(matrix)
    }

    /// Maps `point` from the parent's coordinate space back into the child's layout coordinate
    /// space by inverting the offset and layer transform applied by [`paint_composited`]. Returns
    /// `None` when the transform is singular or non-finite.
    pub(crate) fn inverse_hit_point(&self, frame: Rect, point: Point) -> Option<Point> {
        let mut p = point;

        if let Some(combined) = self.combined_transform() {
            if self.scale_x == 0.0
                || self.scale_y == 0.0
                || !combined.is_finite()
                || combined.determinant().abs() <= 1e-12
            {
                return None;
            }

            let pivot = Point::new(
                frame.x + self.offset.x + self.anchor.x * frame.width,
                frame.y + self.offset.y + self.anchor.y * frame.height,
            );
            let shifted_pivot = Point::new(pivot.x + combined.tx, pivot.y + combined.ty);
            let layer_transform = LayerTransform::from_transform(combined, shifted_pivot);

            p = layer_transform.invert_point(p)?;
            p = Point::new(p.x - combined.tx, p.y - combined.ty);
        }

        Some(Point::new(p.x - self.offset.x, p.y - self.offset.y))
    }
}

/// Composites `inner` into `list` with `effect` applied relative to `frame`.
///
/// Propagates focus rings when only translation (or identity) applies, keeps uniform scaling sharp
/// when no scroll command is inside, restyles a single filled shape analytically without an
/// offscreen layer when possible, and wraps everything else in a [`Layer`].
pub(crate) fn paint_composited(
    effect: &CompositeEffect,
    mut inner: DisplayList,
    frame: Rect,
    list: &mut DisplayList,
) {
    list.absorb(&inner);

    let opacity = if effect.opacity.is_nan() {
        1.0
    } else {
        effect.opacity.clamp(0.0, 1.0)
    };
    let blur = if effect.blur.is_finite() {
        effect.blur.max(0.0)
    } else {
        0.0
    };
    let combined = effect.combined_transform();
    let leaves_rings = combined.is_none()
        && opacity >= 1.0
        && blur <= 0.0
        && effect.color_matrix.is_none()
        && effect.blend == BlendMode::Normal
        && !effect.compositing_group;

    // What changes how the view as a whole looks changes the focus ring in it too.
    if leaves_rings {
        list.pass_rings_of(&mut inner, effect.offset);
    } else {
        inner.draw_rings();
    }

    let mut commands = inner.commands;

    translate(&mut commands, effect.offset.x, effect.offset.y);

    let mut transform: Option<LayerTransform> = None;

    if let Some(combined) = combined {
        if effect.scale_x == 0.0
            || effect.scale_y == 0.0
            || !combined.is_finite()
            || combined.determinant().abs() <= 1e-12
        {
            return;
        }

        let pivot = Point::new(
            frame.x + effect.offset.x + effect.anchor.x * frame.width,
            frame.y + effect.offset.y + effect.anchor.y * frame.height,
        );

        // A uniform scale stays sharp, and is made in the commands, when it can be.
        let uniform_scale_only = effect.rotation == 0.0
            && effect.skew_x == 0.0
            && effect.skew_y == 0.0
            && effect.transform.is_identity()
            && effect.scale_x == effect.scale_y
            && effect.scale_x > 0.0;

        if uniform_scale_only && !contains_scroll(&commands) {
            scaled(&mut commands, effect.scale_x, pivot);
        } else {
            if combined.tx != 0.0 || combined.ty != 0.0 {
                translate(&mut commands, combined.tx, combined.ty);
            }

            let pure_translation =
                combined.a == 1.0 && combined.b == 0.0 && combined.c == 0.0 && combined.d == 1.0;

            if !pure_translation {
                let shifted_pivot = Point::new(pivot.x + combined.tx, pivot.y + combined.ty);

                transform = Some(LayerTransform::from_transform(combined, shifted_pivot));
            }
        }
    }

    let needs_layer = blur > 0.0
        || effect.blend != BlendMode::Normal
        || effect.compositing_group
        || transform.is_some();

    if opacity >= 1.0
        && effect.shadow.is_none()
        && effect.inner_shadow.is_none()
        && effect.color_matrix.is_none()
        && !needs_layer
    {
        list.commands.extend(commands);

        return;
    }

    if opacity <= 0.0 || commands.is_empty() {
        return;
    }

    if !needs_layer
        && restyle_single_shape(
            &mut commands,
            effect.color_matrix.as_ref(),
            opacity,
            effect.shadow.as_ref(),
            effect.inner_shadow.as_ref(),
        )
    {
        list.commands.extend(commands);

        return;
    }

    let Some(bounds) = draw_bounds(&commands) else {
        return;
    };

    list.commands.push(Command::Layer(Box::new(Layer {
        bounds,
        opacity,
        shadow: effect.shadow,
        inner_shadow: effect.inner_shadow,
        blur,
        blur_opaque: effect.blur_opaque,
        color_matrix: effect.color_matrix,
        blend: effect.blend,
        transform,
        mask: None,
        children: commands,
    })));
}

/// A single filled shape, perhaps with shadows already, is filtered and faded by changing its
/// colours and gets its shadows analytically, with no layer. Returns `false` when the commands are
/// not a single filled shape, or the filter cannot be made on colours.
fn restyle_single_shape(
    commands: &mut Vec<Command>,
    matrix: Option<&ColorMatrix>,
    opacity: f32,
    shadow: Option<&Shadow>,
    inner_shadow: Option<&Shadow>,
) -> bool {
    let Some(at) = single_shape(commands) else {
        return false;
    };
    let Command::Rect(shape) = &commands[at] else {
        return false;
    };
    let (rect, radii) = (shape.rect, shape.radii);
    let fill = match matrix {
        Some(matrix) => filtered(&shape.fill, matrix),
        None => Some(shape.fill.clone()),
    };
    let Some(fill) = fill else {
        return false;
    };
    let adjust = |color: Color| {
        matrix
            .map_or(color, |matrix| matrix.apply(color))
            .with_opacity(opacity)
    };

    for command in commands.iter_mut() {
        match command {
            Command::BoxShadow(c) => c.color = adjust(c.color),
            Command::InnerShadow(c) => c.color = adjust(c.color),
            Command::Rect(c) => {
                c.fill = with_opacity(&fill, opacity);
                c.border = adjust(c.border);
            }
            _ => {}
        }
    }

    if let Some(inner) = inner_shadow {
        commands.push(Command::InnerShadow(InnerShadowCommand {
            rect,
            radii,
            color: adjust(inner.color),
            radius: inner.radius,
            offset: Point::new(inner.x, inner.y),
            spread: inner.spread,
        }));
    }

    if let Some(shadow) = shadow {
        // Beneath the shape and any shadows it has already. A sharp corner stays sharp, as the
        // line of a shape does.
        let grow = |r: f32| {
            if r > 0.0 {
                (r + shadow.spread).max(0.0)
            } else {
                0.0
            }
        };

        commands.insert(
            0,
            Command::BoxShadow(BoxShadowCommand {
                rect: rect.translated(shadow.x, shadow.y).inset(-shadow.spread),
                radii: CornerRadii {
                    top_left: grow(radii.top_left),
                    top_right: grow(radii.top_right),
                    bottom_right: grow(radii.bottom_right),
                    bottom_left: grow(radii.bottom_left),
                },
                color: adjust(shadow.color),
                radius: shadow.radius,
            }),
        );
    }

    true
}

/// A single filled shape, perhaps with box shadows before it and inner shadows after: effects on
/// it can be drawn without a layer. Returns the index of the shape.
fn single_shape(commands: &[Command]) -> Option<usize> {
    let at = commands
        .iter()
        .take_while(|c| matches!(c, Command::BoxShadow(_)))
        .count();

    let Some(Command::Rect(shape)) = commands.get(at) else {
        return None;
    };

    if is_clear(&shape.fill) {
        return None;
    }

    commands[at + 1..]
        .iter()
        .all(|c| matches!(c, Command::InnerShadow(_)))
        .then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use elg_render::display::{GlyphRun, InnerShadowCommand, PlacedGlyph, RectCommand, Scroll};

    #[test]
    fn what_a_scroll_view_shows_moves_with_it() {
        let row = Rect::new(10.0, 60.0, 80.0, 20.0);
        let mut commands = vec![Command::Scroll(Scroll {
            id: 1,
            viewport: Rect::new(10.0, 20.0, 80.0, 50.0),
            offset: Point::new(0.0, 30.0),
            children: vec![Command::Rect(RectCommand {
                rect: row,
                radii: CornerRadii::default(),
                fill: ShapeStyle::Color(Color::BLACK),
                border: Color::CLEAR,
                border_width: 0.0,
            })],
        })];

        translate(&mut commands, 100.0, 200.0);

        let Command::Scroll(scroll) = &commands[0] else {
            panic!("a scroll view");
        };
        let Command::Rect(child) = &scroll.children[0] else {
            panic!("a row");
        };

        assert_eq!(scroll.viewport, Rect::new(110.0, 220.0, 80.0, 50.0));
        // The renderer draws it at its place less the offset, which was (10, 30) before.
        assert_eq!(
            child.rect.translated(-scroll.offset.x, -scroll.offset.y),
            row.translated(100.0, 200.0 - 30.0)
        );
    }

    #[test]
    fn scaling_reaches_text_and_inner_shadows() {
        let mut commands = vec![
            Command::Glyphs(GlyphRun {
                font: elg_text::FontId(1),
                kind: elg_text::FieldKind::Multi,
                size: 10.0,
                color: Color::BLACK,
                glyphs: vec![PlacedGlyph {
                    glyph: 1,
                    x: 12.0,
                    y: 8.0,
                }],
                bounds: Rect::new(12.0, 0.0, 6.0, 10.0),
                shadow: None,
                stroke: None,
            }),
            Command::InnerShadow(InnerShadowCommand {
                rect: Rect::new(10.0, 10.0, 20.0, 20.0),
                radii: CornerRadii::default(),
                color: Color::BLACK,
                radius: 4.0,
                offset: Point::new(1.0, 2.0),
                spread: 3.0,
            }),
        ];

        scaled(&mut commands, 2.0, Point::new(10.0, 10.0));

        let Command::Glyphs(run) = &commands[0] else {
            panic!("text");
        };

        assert_eq!(run.size, 20.0);
        assert_eq!((run.glyphs[0].x, run.glyphs[0].y), (14.0, 6.0));
        assert_eq!(run.bounds, Rect::new(14.0, -10.0, 12.0, 20.0));

        let Command::InnerShadow(shadow) = &commands[1] else {
            panic!("a shadow");
        };

        assert_eq!(shadow.rect, Rect::new(10.0, 10.0, 40.0, 40.0));
        assert_eq!(
            (shadow.radius, shadow.offset, shadow.spread),
            (8.0, Point::new(2.0, 4.0), 6.0)
        );
    }
}

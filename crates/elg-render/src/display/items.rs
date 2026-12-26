//! The drawn parts of a scene, flattened, with where each one lands in the window.

use crate::display::{Clip, Command, Layer, Scene, Scroll};
use elg_geometry::Rect;
use elg_paint::{BlendMode, ShapeStyle};

/// The settings of a container that a leaf is drawn inside. Two leaves with equal contexts are
/// drawn under the same clips, scroll offsets and layer effects.
#[derive(Debug, Clone, Copy)]
pub enum Header<'a> {
    Clip(&'a Clip),
    Scroll(&'a Scroll),
    Layer(&'a Layer),
}

impl PartialEq for Header<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Header::Clip(a), Header::Clip(b)) => a.rect == b.rect && a.radii == b.radii,
            (Header::Scroll(a), Header::Scroll(b)) => {
                a.id == b.id && a.viewport == b.viewport && a.offset == b.offset
            }
            (Header::Layer(a), Header::Layer(b)) => {
                a.bounds == b.bounds
                    && a.opacity == b.opacity
                    && a.shadow == b.shadow
                    && a.inner_shadow == b.inner_shadow
                    && a.blur == b.blur
                    && a.blur_opaque == b.blur_opaque
                    && a.color_matrix == b.color_matrix
                    && a.blend == b.blend
                    && a.transform == b.transform
                    && a.mask == b.mask
            }
            _ => false,
        }
    }
}

/// An effect that reads pixels other than its own: a backdrop blur or a blend mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reader {
    /// The window area it reads, in points.
    pub reads: Rect,
    /// The window area it draws, in points.
    pub draws: Rect,
}

/// One leaf command with its place in the window.
#[derive(Debug, Clone)]
pub struct Item<'a> {
    pub leaf: &'a Command,
    /// The containers around it, outermost first.
    pub context: Vec<Header<'a>>,
    /// The window area it can change, in points: its bounds, widened by the effects around it and
    /// limited by the clips around it.
    pub drawn: Rect,
    /// Set when the item reads what is behind it.
    pub reader: Option<Reader>,
}

impl Item<'_> {
    /// Whether the two items draw the same thing in the same way.
    pub fn same_drawing(&self, other: &Item<'_>) -> bool {
        self.leaf == other.leaf && self.context == other.context && self.drawn == other.drawn
    }
}

/// The bounds of a leaf command in its own coordinates, including what its shadow reaches.
fn leaf_bounds(command: &Command) -> (Rect, Option<Reader>) {
    match command {
        Command::Rect(c) => {
            if c.rect.is_empty() {
                return (Rect::default(), None);
            }
            let bounds = c.rect.outset(1.0);
            match &c.fill {
                ShapeStyle::Backdrop(b) => (
                    bounds,
                    Some(Reader {
                        reads: bounds.outset(2.0 * b.blur.max(0.0) + 1.0),
                        draws: bounds,
                    }),
                ),
                _ => (bounds, None),
            }
        }
        // The run's bounds hold its glyphs; the edge ramp, outline, and shadow reach past them.
        Command::Glyphs(c) => {
            if c.bounds.is_empty() {
                (Rect::default(), None)
            } else {
                let stroke = c
                    .stroke
                    .filter(|s| s.color.a > 0.0 && s.width.is_finite() && s.width > 0.0)
                    .map_or(0.0, |s| s.width);
                let mut bounds = c.bounds.outset(1.0 + stroke);

                if let Some(shadow) = c.shadow.filter(|s| s.color.a > 0.0) {
                    let radius = if shadow.radius.is_finite() {
                        shadow.radius.max(0.0)
                    } else {
                        0.0
                    };
                    let dx = if shadow.x.is_finite() { shadow.x } else { 0.0 };
                    let dy = if shadow.y.is_finite() { shadow.y } else { 0.0 };

                    bounds = bounds.union(bounds.translated(dx, dy).outset(2.0 * radius + 1.0));
                }

                (bounds, None)
            }
        }
        Command::BoxShadow(c) => {
            if c.rect.is_empty() {
                (Rect::default(), None)
            } else {
                (c.rect.outset(2.0 * c.radius.max(0.0) + 1.0), None)
            }
        }
        Command::InnerShadow(c) => {
            if c.rect.is_empty() {
                (Rect::default(), None)
            } else {
                (c.rect.outset(1.0), None)
            }
        }
        Command::Path(c) => {
            let b = c.bounds;
            let raw = Rect::new(
                c.offset.x + b.x * c.scale,
                c.offset.y + b.y * c.scale,
                b.width * c.scale,
                b.height * c.scale,
            );
            if raw.is_empty() {
                return (Rect::default(), None);
            }
            let bounds = raw.outset(1.0);
            match &c.fill {
                ShapeStyle::Backdrop(f) => (
                    bounds,
                    Some(Reader {
                        reads: bounds.outset(2.0 * f.blur.max(0.0) + 1.0),
                        draws: bounds,
                    }),
                ),
                _ => (bounds, None),
            }
        }
        Command::Image(c) => (c.rect, None),
        Command::Video(c) => (c.rect, None),
        Command::Clip(_) | Command::Scroll(_) | Command::Layer(_) => (Rect::default(), None),
    }
}

/// How far a layer's effects reach past the content they apply to.
fn widen(drawn: Rect, layer: &Layer) -> Rect {
    let mut out =
        drawn.outset(2.0 * layer.blur.max(0.0) + if layer.blur > 0.0 { 1.0 } else { 0.0 });
    if let Some(shadow) = &layer.shadow {
        let reach = shadow.spread.max(0.0) + 2.0 * shadow.radius.max(0.0) + 1.0;
        out = out.union(drawn.translated(shadow.x, shadow.y).outset(reach));
    }
    out
}

/// One flattened leaf command whose container context lives in a parent-indexed table on
/// [`FlatScene`], avoiding a per-leaf `Vec` allocation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FlatItem<'a> {
    pub leaf: &'a Command,
    pub context: Option<usize>,
    pub drawn: Rect,
    pub reader: Option<Reader>,
}

/// Flattened leaf commands of a scene (or sub-tree) alongside a shared parent-indexed container
/// header table.
pub(crate) struct FlatScene<'a> {
    pub items: Vec<FlatItem<'a>>,
    headers: Vec<(Option<usize>, Header<'a>)>,
}

impl<'a> FlatScene<'a> {
    pub(crate) fn of(scene: &'a Scene) -> Self {
        Self::of_commands(&scene.commands, scene.scale)
    }

    pub(crate) fn of_commands(commands: &'a [Command], scale: f32) -> Self {
        let mut flat = Self {
            items: Vec::new(),
            headers: Vec::new(),
        };
        flat.collect(commands, scale, None);
        flat
    }

    pub(crate) fn same_drawing(&self, a: usize, other: &FlatScene<'_>, b: usize) -> bool {
        let (ia, ib) = (&self.items[a], &other.items[b]);
        if ia.leaf != ib.leaf || ia.drawn != ib.drawn {
            return false;
        }
        let (mut ca, mut cb) = (ia.context, ib.context);
        while let (Some(ha), Some(hb)) = (ca, cb) {
            let (pa, head_a) = &self.headers[ha];
            let (pb, head_b) = &other.headers[hb];
            if head_a != head_b {
                return false;
            }
            ca = *pa;
            cb = *pb;
        }
        ca.is_none() && cb.is_none()
    }

    fn collect(&mut self, commands: &'a [Command], scale: f32, parent: Option<usize>) {
        for command in commands {
            let start = self.items.len();
            match command {
                Command::Clip(clip) => {
                    let node = self.headers.len();
                    self.headers.push((parent, Header::Clip(clip)));
                    self.collect(&clip.children, scale, Some(node));
                    for item in &mut self.items[start..] {
                        item.drawn = item.drawn.intersection(clip.rect);
                        if let Some(r) = &mut item.reader {
                            r.reads = r.reads.intersection(clip.rect);
                            r.draws = r.draws.intersection(clip.rect);
                        }
                    }
                }
                Command::Scroll(scroll) => {
                    let node = self.headers.len();
                    self.headers.push((parent, Header::Scroll(scroll)));
                    self.collect(&scroll.children, scale, Some(node));
                    let whole = |v: f32| {
                        if scale > 0.0 {
                            (v * scale).round() / scale
                        } else {
                            v
                        }
                    };
                    let (dx, dy) = (whole(scroll.offset.x), whole(scroll.offset.y));
                    let shift = |r: Rect| r.translated(-dx, -dy).intersection(scroll.viewport);
                    for item in &mut self.items[start..] {
                        item.drawn = shift(item.drawn);
                        if let Some(r) = &mut item.reader {
                            r.reads = shift(r.reads);
                            r.draws = shift(r.draws);
                        }
                    }
                }
                Command::Layer(layer) => {
                    let node = self.headers.len();
                    self.headers.push((parent, Header::Layer(layer)));
                    self.collect(&layer.children, scale, Some(node));

                    // What masks the layer can change all of the layer, and text that masks it waits
                    // for its glyphs like any other.
                    if let Some(mask) = &layer.mask {
                        let masking = self.items.len();

                        self.collect(mask, scale, Some(node));

                        for item in &mut self.items[masking..] {
                            item.drawn = layer.bounds;
                            item.reader = None;
                        }
                    }

                    for item in &mut self.items[start..] {
                        let place = |r: Rect| {
                            let r = widen(r, layer);
                            match &layer.transform {
                                Some(t) => t.apply_rect(r),
                                None => r,
                            }
                        };
                        item.drawn = place(item.drawn);
                        if let Some(r) = &mut item.reader {
                            r.reads = place(r.reads);
                            r.draws = place(r.draws);
                        }
                    }
                    if layer.blend != BlendMode::Normal {
                        let area = self.items[start..]
                            .iter()
                            .fold(Rect::default(), |acc, item| acc.union(item.drawn));
                        for item in &mut self.items[start..] {
                            item.reader = Some(match item.reader {
                                Some(own) => Reader {
                                    reads: own.reads.union(area),
                                    draws: own.draws.union(area),
                                },
                                None => Reader {
                                    reads: area,
                                    draws: area,
                                },
                            });
                        }
                    }
                }
                leaf => {
                    let (drawn, reader) = leaf_bounds(leaf);
                    self.items.push(FlatItem {
                        leaf,
                        context: parent,
                        drawn,
                        reader,
                    });
                }
            }
        }
    }
}

/// The leaf commands of `scene` in painter's order, each with the window area it can change.
pub fn items(scene: &Scene) -> Vec<Item<'_>> {
    let flat = FlatScene::of(scene);
    flat.items
        .into_iter()
        .map(|item| {
            let mut context = Vec::new();
            let mut cursor = item.context;
            while let Some(idx) = cursor {
                let (parent, header) = flat.headers[idx];
                context.push(header);
                cursor = parent;
            }
            context.reverse();
            Item {
                leaf: item.leaf,
                context,
                drawn: item.drawn,
                reader: item.reader,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::{BoxShadowCommand, RectCommand};
    use elg_geometry::{CornerRadii, Point, Size};
    use elg_paint::{BackdropFill, Color, LayerTransform, Shadow};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Command {
        Command::Rect(RectCommand {
            rect: Rect::new(x, y, w, h),
            radii: CornerRadii::default(),
            fill: ShapeStyle::Color(Color::WHITE),
            border: Color::CLEAR,
            border_width: 0.0,
        })
    }

    fn scene(commands: Vec<Command>) -> Scene {
        Scene {
            size: Size::new(200.0, 200.0),
            scale: 1.0,
            background: Color::BLACK,
            commands,
        }
    }

    fn layer(children: Vec<Command>) -> Layer {
        Layer {
            bounds: Rect::new(0.0, 0.0, 100.0, 100.0),
            opacity: 1.0,
            shadow: None,
            inner_shadow: None,
            blur: 0.0,
            blur_opaque: false,
            color_matrix: None,
            blend: BlendMode::Normal,
            transform: None,
            mask: None,
            children,
        }
    }

    #[test]
    fn a_rect_is_drawn_one_point_past_its_edge_for_anti_aliasing() {
        let s = scene(vec![rect(10.0, 10.0, 20.0, 20.0)]);
        assert_eq!(items(&s)[0].drawn, Rect::new(9.0, 9.0, 22.0, 22.0));
    }

    #[test]
    fn clips_limit_what_is_drawn() {
        let s = scene(vec![Command::Clip(Clip {
            rect: Rect::new(0.0, 0.0, 15.0, 15.0),
            radii: CornerRadii::default(),
            children: vec![rect(10.0, 10.0, 20.0, 20.0)],
        })]);
        assert_eq!(items(&s)[0].drawn, Rect::new(9.0, 9.0, 6.0, 6.0));
    }

    #[test]
    fn scrolling_content_moves_by_the_offset_and_stays_in_the_viewport() {
        let s = scene(vec![Command::Scroll(Scroll {
            id: 1,
            viewport: Rect::new(0.0, 0.0, 50.0, 50.0),
            offset: Point::new(0.0, 30.0),
            children: vec![rect(0.0, 40.0, 20.0, 100.0)],
        })]);
        assert_eq!(items(&s)[0].drawn, Rect::new(0.0, 9.0, 21.0, 41.0));
    }

    #[test]
    fn layer_effects_widen_what_their_content_can_change() {
        let mut l = layer(vec![rect(40.0, 40.0, 10.0, 10.0)]);
        l.blur = 5.0;
        l.shadow = Some(Shadow {
            radius: 4.0,
            x: 20.0,
            ..Shadow::default()
        });
        let s = scene(vec![Command::Layer(Box::new(l))]);
        let drawn = items(&s)[0].drawn;
        let content = Rect::new(39.0, 39.0, 12.0, 12.0);
        assert!(drawn.intersection(content) == content, "keeps the content");
        assert!(
            drawn.max_x() >= 51.0 + 20.0 + 8.0,
            "the shadow reaches 20 points right plus its blur: {drawn:?}"
        );
        assert!(
            drawn.min_x() <= 39.0 - 10.0,
            "the blur reaches past the left edge: {drawn:?}"
        );
    }

    #[test]
    fn a_layer_transform_moves_the_bounds_with_it() {
        let mut l = layer(vec![rect(10.0, 10.0, 10.0, 10.0)]);
        l.transform = Some(LayerTransform::rotate_scale(
            0.0,
            2.0,
            2.0,
            Point::new(0.0, 0.0),
        ));
        let s = scene(vec![Command::Layer(Box::new(l))]);
        assert_eq!(items(&s)[0].drawn, Rect::new(18.0, 18.0, 24.0, 24.0));
    }

    #[test]
    fn backdrop_fills_and_blend_layers_are_readers() {
        let backdrop = Command::Rect(RectCommand {
            fill: ShapeStyle::Backdrop(BackdropFill {
                blur: 10.0,
                ..BackdropFill::default()
            }),
            ..match rect(50.0, 50.0, 20.0, 20.0) {
                Command::Rect(r) => r,
                _ => unreachable!(),
            }
        });
        let s = scene(vec![rect(0.0, 0.0, 5.0, 5.0), backdrop]);
        let found = items(&s);
        assert!(found[0].reader.is_none());
        let reader = found[1].reader.unwrap();
        assert!(
            reader
                .reads
                .outset(-1.0)
                .intersection(reader.draws.outset(-1.0))
                == reader.draws.outset(-1.0)
        );
        assert!(reader.reads.width > reader.draws.width + 30.0);

        let mut l = layer(vec![
            rect(10.0, 10.0, 10.0, 10.0),
            rect(60.0, 60.0, 10.0, 10.0),
        ]);
        l.blend = BlendMode::Multiply;
        let blended = scene(vec![Command::Layer(Box::new(l))]);
        let items = items(&blended);
        assert_eq!(items[0].reader, items[1].reader);
        assert_eq!(
            items[0].reader.unwrap().draws,
            Rect::new(9.0, 9.0, 62.0, 62.0)
        );
    }

    #[test]
    fn same_drawing_compares_the_leaf_and_the_containers_around_it() {
        let inside = |clip: f32| {
            scene(vec![Command::Clip(Clip {
                rect: Rect::new(0.0, 0.0, clip, 100.0),
                radii: CornerRadii::default(),
                children: vec![rect(1.0, 1.0, 5.0, 5.0)],
            })])
        };
        let (a, b, c) = (inside(50.0), inside(50.0), inside(60.0));
        assert!(items(&a)[0].same_drawing(&items(&b)[0]));
        assert!(!items(&a)[0].same_drawing(&items(&c)[0]));
        let shadow = Command::BoxShadow(BoxShadowCommand {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            radii: CornerRadii::default(),
            color: Color::BLACK,
            radius: 6.0,
        });
        assert_eq!(
            items(&scene(vec![shadow]))[0].drawn,
            Rect::new(-13.0, -13.0, 36.0, 36.0)
        );
    }
}

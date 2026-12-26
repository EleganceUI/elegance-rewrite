//! Turning a scene into quad instances.

use crate::display::{
    BoxShadowCommand, Command, ContentMode, GlyphRun, Image, ImageCommand, InnerShadowCommand,
    Layer, PathCommand, RectCommand, Scene, Scroll, VideoCommand, VideoFrame, VideoFrames,
    content_bounds,
};
use crate::gpu::tiles::{TILE_SIDE, TileKey, TileLookup, TileUse};
use crate::gpu::{Effects, GlyphPlacements, PathMask, glyph_key};
use crate::gpu::{Kind, Paint, QuadInstance, downsample_factor};
use elg_geometry::{CornerRadii, Point, Rect};
use elg_paint::{
    AngularGradient, BackdropFill, BlendMode, Color, ColorMatrix, ColorSpace, EllipticalGradient,
    LinearGradient, RadialGradient, ShapeStyle, SpreadMode, Stops,
};
use elg_text::{FIELD_EM_PIXELS, FIELD_RANGE};
use std::collections::HashSet;
use std::sync::Arc;

/// What a quad samples besides its own colour.
#[derive(Debug, Clone)]
pub enum Source {
    Image(Arc<Image>),
    /// A path's coverage mask.
    Mask(PathMask),
    /// The glyph atlas page.
    Atlas,
    /// The converted image of a source's frame.
    Video(VideoFrame),
    /// The image of a layer pass drawn earlier in the frame.
    Layer(u32),
    /// The blurred alpha of a layer drawn earlier, for its shadow.
    LayerShadow(u32),
    /// The blurred inverse alpha of a layer drawn earlier, over the layer itself, for its inner shadow.
    LayerInnerShadow(u32),
}

/// One render pass: a layer's image, or the window itself (the last pass).
#[derive(Debug, Default)]
pub struct Pass {
    /// The layer this pass draws, or `None` for the window.
    pub layer: Option<u32>,
    /// The size of the image in pixels (the window's, for the last pass).
    pub size: (u32, u32),
    /// A blur to apply to the finished image, for a blurred layer.
    pub blur: Option<BlurSpec>,
    /// A blur of the image's alpha, for the layer's drop shadow.
    pub shadow_blur: Option<f32>,
    /// A blur of the image's inverse alpha, for the layer's inner shadow.
    pub inner_shadow_blur: Option<f32>,
    /// A pass drawn earlier whose alpha limits what this image shows.
    pub mask: Option<u32>,
    /// What it draws.
    pub batch: QuadBatch,
}

/// A Gaussian blur of a layer's image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlurSpec {
    /// Sigma in pixels.
    pub sigma: f32,
    /// Whether the content fills the image, so its edges stay sharp instead of fading.
    pub clamp_edges: bool,
}

/// All the passes of a frame, in the order they must run: each layer before whatever uses it, the
/// window last.
#[derive(Debug, Default)]
pub struct Plan {
    pub passes: Vec<Pass>,
    /// The scroll view tiles the passes composite, drawn by the plan or kept from before.
    pub tiles: Vec<TileUse>,
}

/// An instance that reads what the pass has drawn so far: a backdrop fill or a blended layer. The
/// pass is split before it, and the part of the image it reads is copied out first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReaderSpec {
    /// The part of the pass's image to copy, in whole pixels inside the image.
    pub region: Rect,
    /// Sigma of the blur applied to the copy, in pixels; 0 for none.
    pub sigma: f32,
}

/// Instances in painter's order, the gradient stops they refer to, and what could not be drawn.
#[derive(Debug, Default)]
pub struct QuadBatch {
    pub instances: Vec<QuadInstance>,
    /// For each instance, the image or path mask it samples, if any.
    pub sources: Vec<Option<Source>>,
    /// For each instance, what it reads of the pass so far, if anything.
    pub readers: Vec<Option<ReaderSpec>>,
    /// Pairs of vectors per stop: straight sRGB colour, then `(location, 0, 0, 0)`.
    pub stops: Vec<[f32; 4]>,
    /// How many commands this batch cannot draw yet (glyphs, paths, images, video, layers).
    pub unsupported: usize,
}

/// The clips around a command: the innermost shape (analytic) and the rectangle of all the
/// enclosing ones (a scissor), in pixels.
#[derive(Clone, Copy)]
struct ClipState {
    shape: Rect,
    radii: [f32; 4],
    scissor: Rect,
    /// Scroll offsets accumulated so far, in points.
    shift: Point,
    /// Where the current pass's image sits in the window, in pixels.
    origin: Point,
    /// The whole image of the current pass, in its own pixels.
    image: Rect,
    /// The part of the image this plan draws; the whole of it unless only some is damaged.
    region: Rect,
    /// Whether a scroll view here may be drawn from tiles: only in the window's own pass.
    tileable: bool,
}

struct Builder<'a> {
    glyphs: &'a GlyphPlacements,
    scale: f32,
    effects: Effects,
    /// The quads of the pass being built.
    current: QuadBatch,
    /// Passes that are done: layers, innermost first.
    finished: Vec<Pass>,
    next_layer: u32,
    /// Which tiles are kept, when scroll views are drawn from tiles.
    tiles: Option<&'a mut dyn TileLookup>,
    /// Scroll ids that are drawn directly.
    direct: Option<&'a HashSet<u64>>,
    /// The frame of each video source, taken once for the whole frame.
    videos: Option<&'a VideoFrames>,
    tile_uses: Vec<TileUse>,
    /// How many more tiles may be drawn ahead of time. `Some` makes the builder plan nothing but
    /// those tiles: it leaves out the window's pass and what the frame shows.
    ahead: Option<usize>,
    /// The passes of the tiles drawn ahead, with the layers inside them.
    ahead_passes: Vec<Pass>,
}

fn radii_in_pixels(radii: CornerRadii, scale: f32, rect: Rect) -> [f32; 4] {
    // Each corner is limited to half the shorter side, so a radius never outgrows its rectangle.
    let limit = (rect.width.min(rect.height) / 2.0).max(0.0);
    [
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
    ]
    .map(|r| (r * scale).max(0.0).min(limit))
}

fn as_vec(rect: Rect) -> [f32; 4] {
    [rect.x, rect.y, rect.width, rect.height]
}

fn gradient_flags(spread: SpreadMode, color_space: ColorSpace) -> f32 {
    let spread_bits = match spread {
        SpreadMode::Pad => 0_u32,
        SpreadMode::Repeat => 1_u32,
        SpreadMode::Reflect => 2_u32,
    };
    let space_bits = match color_space {
        ColorSpace::Srgb => 0_u32,
        ColorSpace::Oklab => 1_u32,
        ColorSpace::Oklch => 2_u32,
    };

    (spread_bits | (space_bits << 2)) as f32
}

impl Builder<'_> {
    fn pixels(&self, rect: Rect, clip: &ClipState) -> Rect {
        let s = self.scale;
        Rect::new(
            (rect.x + clip.shift.x) * s - clip.origin.x,
            (rect.y + clip.shift.y) * s - clip.origin.y,
            rect.width * s,
            rect.height * s,
        )
    }

    fn instance(&self, kind: Kind, rect: Rect, clip: &ClipState) -> QuadInstance {
        QuadInstance {
            rect: as_vec(rect),
            clip_rect: as_vec(clip.shape),
            clip_radii: clip.radii,
            clip_scissor: as_vec(clip.scissor),
            ..QuadInstance::new(kind)
        }
    }

    fn push_stops(&mut self, stops: &Stops) -> (u32, u32) {
        let sorted = stops.sorted();
        let first = (self.current.stops.len() / 2) as u32;
        for stop in &sorted {
            let c = stop.color.clamped();
            self.current.stops.push([c.r, c.g, c.b, c.a]);
            self.current.stops.push([stop.location, 0.0, 0.0, 0.0]);
        }
        (first, sorted.len() as u32)
    }

    fn fill(
        &mut self,
        mut quad: QuadInstance,
        style: &ShapeStyle,
        rect: Rect,
    ) -> Option<QuadInstance> {
        let s = self.scale;
        match style {
            ShapeStyle::Color(color) => {
                quad.color = color.to_linear_premultiplied();
            }
            ShapeStyle::Linear(LinearGradient {
                stops,
                start,
                end,
                spread,
                color_space,
            }) => {
                let (a, b) = (start.resolve(rect), end.resolve(rect));
                let (first, count) = self.push_stops(stops);
                quad = quad.with_paint(Paint::Linear, first, count);
                quad.gradient = [a.x, a.y, b.x, b.y];
                quad.extra[1] = gradient_flags(*spread, *color_space);
            }
            ShapeStyle::Radial(RadialGradient {
                stops,
                center,
                start_radius,
                end_radius,
                spread,
                color_space,
            }) => {
                let c = center.resolve(rect);
                let (first, count) = self.push_stops(stops);
                quad = quad.with_paint(Paint::Radial, first, count);
                quad.gradient = [c.x, c.y, start_radius * s, end_radius * s];
                quad.extra[1] = gradient_flags(*spread, *color_space);
            }
            ShapeStyle::Elliptical(EllipticalGradient {
                stops,
                center,
                start_radius,
                end_radius,
                spread,
                color_space,
            }) => {
                let c = center.resolve(rect);
                let (first, count) = self.push_stops(stops);
                quad = quad.with_paint(Paint::Elliptical, first, count);
                quad.gradient = [c.x, c.y, rect.width, rect.height];
                quad.extra[1] = gradient_flags(*spread, *color_space);
                quad.extra[2] = *start_radius;
                quad.extra[3] = *end_radius;
            }
            ShapeStyle::Angular(AngularGradient {
                stops,
                center,
                start_angle,
                end_angle,
                spread,
                color_space,
            }) => {
                let c = center.resolve(rect);
                let (first, count) = self.push_stops(stops);
                quad = quad.with_paint(Paint::Angular, first, count);
                quad.gradient = [c.x, c.y, start_angle.to_radians(), end_angle.to_radians()];
                quad.extra[1] = gradient_flags(*spread, *color_space);
            }
            // With fewer effects a backdrop is its shape filled with the tint (the theme's
            // background), the brightness added to each channel, at 0.85 opacity. Saturation, noise
            // and blur are ignored, and what is behind it is not read.
            ShapeStyle::Backdrop(fill) if self.effects == Effects::Fewer => {
                let lift = |c: f32| (c + fill.brightness).clamp(0.0, 1.0);
                let tint = fill.tint.clamped();
                let flat = Color::new(lift(tint.r), lift(tint.g), lift(tint.b), tint.a);
                quad.color = flat.with_opacity(0.85).to_linear_premultiplied();
            }
            // Full effects read what was drawn behind the shape; the caller sets that up.
            ShapeStyle::Backdrop(_) => {}
        }
        Some(quad)
    }

    fn rect(&mut self, c: &RectCommand, clip: &ClipState) {
        let rect = self.pixels(c.rect, clip);
        let border_width = if c.border_width.is_finite() {
            c.border_width.max(0.0)
        } else {
            0.0
        };
        let has_border = border_width > 0.0 && c.border.a > 0.0;
        let fill_visible = !matches!(&c.fill, ShapeStyle::Color(color) if color.a <= 0.0);
        if rect.is_empty() || !(fill_visible || has_border) {
            return;
        }
        let mut quad = self.instance(Kind::Rect, rect, clip);
        quad.shape = radii_in_pixels(c.radii, self.scale, rect);
        if has_border {
            quad.params[0] = border_width * self.scale;
            quad.border_color = c.border.to_linear_premultiplied();
        }
        let Some(mut quad) = self.fill(quad, &c.fill, rect) else {
            self.current.unsupported += 1;
            return;
        };
        let reader = match &c.fill {
            ShapeStyle::Backdrop(fill) if self.effects == Effects::Full => {
                let Some(reader) = self.backdrop(fill, rect, &mut quad, clip) else {
                    return;
                };
                Some(reader)
            }
            _ => None,
        };
        self.push_reading(quad, None, reader);
    }

    fn box_shadow(&mut self, c: &BoxShadowCommand, clip: &ClipState) {
        let rect = self.pixels(c.rect, clip);
        if rect.is_empty() || c.color.a <= 0.0 {
            return;
        }
        let mut quad = self.instance(Kind::BoxShadow, rect, clip);
        quad.shape = radii_in_pixels(c.radii, self.scale, rect);
        quad.color = c.color.to_linear_premultiplied();
        let radius = if c.radius.is_finite() {
            c.radius.max(0.0)
        } else {
            0.0
        };
        quad.extra[1] = radius * self.scale / 2.0;
        self.push(quad, None);
    }

    fn inner_shadow(&mut self, c: &InnerShadowCommand, clip: &ClipState) {
        let rect = self.pixels(c.rect, clip);
        if rect.is_empty() || c.color.a <= 0.0 {
            return;
        }
        let s = self.scale;
        let mut quad = self.instance(Kind::InnerShadow, rect, clip);
        quad.shape = radii_in_pixels(c.radii, s, rect);
        quad.color = c.color.to_linear_premultiplied();
        let spread = if c.spread.is_finite() { c.spread } else { 0.0 };
        let radius = if c.radius.is_finite() {
            c.radius.max(0.0)
        } else {
            0.0
        };
        quad.params[0] = spread * s;
        quad.border_color = [c.offset.x * s, c.offset.y * s, 0.0, 0.0];
        quad.extra[1] = radius * s / 2.0;
        self.push(quad, None);
    }

    fn image(&mut self, c: &ImageCommand, clip: &ClipState) {
        let rect = self.pixels(c.rect, clip);
        if rect.is_empty() || c.opacity.is_nan() || c.opacity <= 0.0 {
            return;
        }
        let mut quad = self.instance(Kind::Image, rect, clip);
        let uv = c.uv;
        quad.shape = [uv.x, uv.y, uv.max_x(), uv.max_y()];
        quad.color = [0.0, 0.0, 0.0, c.opacity.min(1.0)];
        self.push(quad, Some(Source::Image(c.image.clone())));
    }

    fn video(&mut self, c: &VideoCommand, clip: &ClipState) {
        // Without the frames of the sources there is nothing to draw it from.
        let Some(frames) = self.videos else {
            self.current.unsupported += 1;

            return;
        };

        let Some(frame) = frames.get(c.source.id()).filter(|f| f.is_drawable()) else {
            return;
        };

        let finite = [c.rect.x, c.rect.y, c.rect.width, c.rect.height]
            .iter()
            .all(|v| v.is_finite());

        if !finite || c.opacity.is_nan() || c.opacity <= 0.0 {
            return;
        }

        let target = match c.content_mode {
            Some(mode) => fitted(c.rect, frame, mode),
            None => c.rect,
        };

        let rect = self.pixels(target, clip);

        if rect.is_empty() {
            return;
        }

        let mut quad = self.instance(Kind::Image, rect, clip);

        // A picture that fills its rectangle reaches past it, and only what is inside shows.
        if c.content_mode.is_some() {
            let own = self.pixels(c.rect, clip);

            quad.clip_scissor = as_vec(clip.scissor.intersection(own));
        }

        // A texture coordinate that runs backwards mirrors the picture.
        let uv = c.uv;

        quad.shape = [uv.x, uv.y, uv.max_x(), uv.max_y()];
        quad.color = [0.0, 0.0, 0.0, c.opacity.min(1.0)];
        // A frame is sampled with straight alpha.
        quad.params[0] = 1.0;

        self.push(quad, Some(Source::Video(frame.clone())));
    }

    fn path(&mut self, c: &PathCommand, clip: &ClipState) {
        let s = self.scale;
        let scale = c.scale * s;
        // In the pass's own pixels, like every other command's place.
        let offset = Point::new(
            (c.offset.x + clip.shift.x) * s - clip.origin.x,
            (c.offset.y + clip.shift.y) * s - clip.origin.y,
        );
        let b = c.bounds;
        let shape = Rect::new(
            offset.x + b.x * scale,
            offset.y + b.y * scale,
            b.width * scale,
            b.height * scale,
        );
        // Only the visible part gets a mask, however large the path is. The mask does not depend on
        // which part of the window is being redrawn, so it is made once and reused by every frame.
        let visible = shape
            .outset(1.0)
            .intersection(clip.scissor.intersection(clip.shape));
        if visible.is_empty() || c.polygons.is_empty() || !visible.intersects(clip.region) {
            return;
        }
        let (x0, y0) = (
            visible.min_x().floor() as i32,
            visible.min_y().floor() as i32,
        );
        let (x1, y1) = (visible.max_x().ceil() as i32, visible.max_y().ceil() as i32);
        let size = (
            x1.saturating_sub(x0).max(0) as u32,
            y1.saturating_sub(y0).max(0) as u32,
        );
        let area = Rect::new(x0 as f32, y0 as f32, size.0 as f32, size.1 as f32);
        let mut quad = self.instance(Kind::Path, area, clip);
        // Normalized UVs let hardware bilinear sampling average 2x2 supersampled masks (16x AA)
        // or sample 1x masks at exact texel centers with no extra pass.
        quad.shape = [0.0, 0.0, 1.0, 1.0];
        let Some(mut quad) = self.fill(quad, &c.fill, shape) else {
            self.current.unsupported += 1;
            return;
        };
        let reader = match &c.fill {
            ShapeStyle::Backdrop(fill) if self.effects == Effects::Full => {
                let Some(reader) = self.backdrop(fill, area, &mut quad, clip) else {
                    return;
                };
                Some(reader)
            }
            _ => None,
        };
        let mask = PathMask {
            polygons: c.polygons.clone(),
            scale,
            offset,
            origin: (x0, y0),
            size,
            rule: c.rule,
        };
        self.push_reading(quad, Some(Source::Mask(mask)), reader);
    }

    /// Adds a colour filter to the stop table as six vectors (the rows, the offsets, padding) and
    /// returns where it starts.
    fn push_matrix(&mut self, matrix: &ColorMatrix) -> u32 {
        let m = &matrix.0;
        let start = self.current.stops.len() as u32;
        for row in 0..4 {
            self.current
                .stops
                .push([m[row * 5], m[row * 5 + 1], m[row * 5 + 2], m[row * 5 + 3]]);
        }
        self.current.stops.push([m[4], m[9], m[14], m[19]]);
        self.current.stops.push([0.0; 4]);
        start
    }

    fn layer(&mut self, l: &Layer, clip: &ClipState) {
        if l.opacity.is_nan() || l.opacity <= 0.0 {
            return;
        }
        // The layer's image covers its bounds where they are visible, however large they are.
        let visible = clip
            .scissor
            .intersection(clip.shape)
            .intersection(clip.region);
        // A blur draws from beyond the bounds, so the image reaches that far on every side; an
        // opaque layer instead repeats its edge, and keeps it sharp.
        let fewer = self.effects == Effects::Fewer;
        let sigma = if l.blur.is_finite() && l.blur > 0.0 && !fewer {
            l.blur * self.scale / 2.0
        } else {
            0.0
        };
        let margin = if sigma > 0.0 && !l.blur_opaque {
            (4.0 * sigma).ceil().min(2048.0) + 2.0
        } else {
            0.0
        };
        // A drop shadow comes from the layer's alpha, moved, so the image also reaches the shadow.
        let shadow = l.shadow.filter(|shadow| shadow.color.a > 0.0 && !fewer);
        let shadow_sigma = shadow.map_or(0.0, |shadow| {
            let r = if shadow.radius.is_finite() {
                shadow.radius.max(0.0)
            } else {
                0.0
            };
            r * self.scale / 2.0
        });
        let shadow_margin = if shadow_sigma > 0.0 {
            (4.0 * shadow_sigma).ceil().min(2048.0) + 2.0
        } else {
            0.0
        };
        let shadow_move = shadow.map_or((0.0, 0.0), |shadow| {
            (shadow.x * self.scale, shadow.y * self.scale)
        });
        let own = self.pixels(l.bounds, clip);
        // Pad symmetrically around the layer's own bounds so blur tails on the side opposite
        // `shadow_move` fit inside the offscreen texture; `LayerShadow` translates the quad when
        // compositing. Transformed (rotated/scaled) layers also get a 2 px transparent border so
        // bilinear sampling smoothly anti-aliases rotated edges instead of hard-clipping at the
        // non-multisampled quad boundary.
        let transform_pad = if l.transform.is_some() && (sigma <= 0.0 || !l.blur_opaque) {
            2.0
        } else {
            0.0
        };
        let pad = margin.max(shadow_margin).max(transform_pad);
        let whole = own.outset(pad);
        let reach = pad + shadow_move.0.abs().max(shadow_move.1.abs());
        // A turned or scaled layer is sampled from anywhere in its image, so it is made whole.
        // For blurred layers clipped to a damage rect, keep the extent anchored to the full window
        // clip (when reasonably sized) so the blurred offscreen result stays cacheable across
        // damage rects and frames instead of re-blurring per damage rect.
        let bounds = if l.transform.is_some() {
            whole
        } else {
            let in_region = whole.intersection(visible.outset(reach));
            if in_region.is_empty() {
                in_region
            } else if sigma > 0.0 {
                let window_visible = clip.scissor.intersection(clip.shape);
                let stable = whole.intersection(window_visible.outset(reach));
                if !stable.is_empty() && stable.width <= 2048.0 && stable.height <= 2048.0 {
                    stable
                } else {
                    in_region
                }
            } else {
                in_region
            }
        };
        if bounds.is_empty() {
            return;
        }
        let (x0, y0) = (bounds.min_x().floor(), bounds.min_y().floor());
        let (x1, y1) = (bounds.max_x().ceil(), bounds.max_y().ceil());
        let extent = Rect::new(x0, y0, x1 - x0, y1 - y0);
        let size = (extent.width as u32, extent.height as u32);
        let inside = Rect::new(0.0, 0.0, extent.width, extent.height);
        let inner = ClipState {
            shape: inside,
            radii: [0.0; 4],
            scissor: inside,
            shift: clip.shift,
            origin: Point::new(clip.origin.x + x0, clip.origin.y + y0),
            image: inside,
            region: inside,
            tileable: false,
        };
        // A blend mode reads what is behind the layer, as it stands when the layer is composited. A
        // layer whose blend area misses the image draws nothing, so that is settled before anything
        // of the layer is made.
        let blend_region = (l.blend != BlendMode::Normal).then(|| {
            if l.transform.is_some() {
                clip.image
            } else {
                let wide = extent.intersection(clip.image);
                let (x0, y0) = (wide.min_x().floor(), wide.min_y().floor());
                Rect::new(x0, y0, wide.max_x().ceil() - x0, wide.max_y().ceil() - y0)
            }
        });
        if blend_region.is_some_and(|region| region.is_empty()) {
            return;
        }
        let id = self.next_layer;
        self.next_layer += 1;
        let outer = std::mem::take(&mut self.current);
        self.commands(&l.children, &inner);
        let batch = std::mem::replace(&mut self.current, outer);
        self.current.unsupported += batch.unsupported;
        // The mask is drawn into an image of its own, the same size and place; the layer's image
        // keeps only what the mask's alpha leaves of it.
        let mask = l.mask.as_ref().map(|children| {
            let mask_id = self.next_layer;
            self.next_layer += 1;
            let outer = std::mem::take(&mut self.current);
            self.commands(children, &inner);
            let batch = std::mem::replace(&mut self.current, outer);
            self.current.unsupported += batch.unsupported;
            self.finished.push(Pass {
                layer: Some(mask_id),
                size,
                blur: None,
                shadow_blur: None,
                inner_shadow_blur: None,
                mask: None,
                batch: QuadBatch {
                    unsupported: 0,
                    ..batch
                },
            });
            mask_id
        });
        // An inner shadow follows the layer's own image, so it is skipped for turned or blurred
        // layers, whose image is not drawn one for one.
        let inner_shadow = l.inner_shadow.filter(|s| s.color.a > 0.0 && !fewer);
        let inner_ok = l.transform.is_none() && sigma <= 0.0;
        if inner_shadow.is_some() && !inner_ok {
            self.current.unsupported += 1;
        }
        let inner_shadow = inner_shadow.filter(|_| inner_ok);
        let inner_sigma = inner_shadow.map_or(0.0, |s| {
            let r = if s.radius.is_finite() {
                s.radius.max(0.0)
            } else {
                0.0
            };
            r * self.scale / 2.0
        });
        self.finished.push(Pass {
            layer: Some(id),
            size,
            mask,
            inner_shadow_blur: inner_shadow.map(|_| inner_sigma),
            shadow_blur: shadow.map(|_| shadow_sigma),
            blur: (sigma > 0.0).then_some(BlurSpec {
                sigma,
                clamp_edges: l.blur_opaque,
            }),
            batch: QuadBatch {
                unsupported: 0,
                ..batch
            },
        });
        if let Some(shadow) = shadow {
            if shadow.spread.is_finite() && shadow.spread != 0.0 {
                self.current.unsupported += 1;
            }
            let factor = downsample_factor(shadow_sigma) as f32;
            let mut quad = self.instance(
                Kind::LayerShadow,
                extent.translated(shadow_move.0, shadow_move.1),
                clip,
            );
            quad.shape = [0.0, 0.0, extent.width / factor, extent.height / factor];
            quad.color = shadow
                .color
                .with_opacity(l.opacity.min(1.0))
                .to_linear_premultiplied();
            if let Some(t) = &l.transform {
                quad.gradient = [t.a, t.b, t.c, t.d];
                let pivot = self.pixels(Rect::new(t.pivot.x, t.pivot.y, 0.0, 0.0), clip);
                quad.extra[2] = pivot.x + shadow_move.0;
                quad.extra[3] = pivot.y + shadow_move.1;
            }
            self.push(quad, Some(Source::LayerShadow(id)));
        }
        // The layer's pixels, copied one for one into place, with the layer's opacity.
        let mut quad = self.instance(Kind::Layer, extent, clip);
        // A wide blur is drawn smaller than its layer, so the quad addresses fewer texels.
        let factor = if sigma > 0.0 {
            downsample_factor(sigma)
        } else {
            1
        } as f32;
        quad.shape = [0.0, 0.0, extent.width / factor, extent.height / factor];
        quad.color = [0.0, 0.0, 0.0, l.opacity.min(1.0)];
        if let Some(matrix) = &l.color_matrix {
            quad.params[0] = self.push_matrix(matrix) as f32 + 1.0;
        }
        let mut reader = None;
        if let Some(region) = blend_region {
            quad.params[2] = l.blend as u32 as f32;
            quad.border_color = [region.x, region.y, 0.0, 0.0];
            reader = Some(ReaderSpec { region, sigma: 0.0 });
        }
        match &l.transform {
            // Turned or scaled: sampled with filtering, about a pivot in this pass's pixels.
            Some(t) => {
                quad.gradient = [t.a, t.b, t.c, t.d];
                let pivot = self.pixels(Rect::new(t.pivot.x, t.pivot.y, 0.0, 0.0), clip);
                quad.extra[2] = pivot.x;
                quad.extra[3] = pivot.y;
            }
            // Copied texel for texel.
            None if sigma <= 0.0 => quad.params[3] = 1.0,
            None => {}
        }
        self.push_reading(quad, Some(Source::Layer(id)), reader);
        if let Some(shadow) = inner_shadow {
            if shadow.spread.is_finite() && shadow.spread != 0.0 {
                self.current.unsupported += 1;
            }
            let factor = downsample_factor(inner_sigma) as f32;
            let mut quad = self.instance(Kind::LayerInnerShadow, extent, clip);
            quad.shape = [0.0, 0.0, extent.width, extent.height];
            quad.color = shadow
                .color
                .with_opacity(l.opacity.min(1.0))
                .to_linear_premultiplied();
            quad.border_color = [
                shadow.x * self.scale,
                shadow.y * self.scale,
                1.0 / factor,
                0.0,
            ];
            self.push(quad, Some(Source::LayerInnerShadow(id)));
        }
    }

    /// Emits glyph quads for `run` shifted by `shift` points, optionally with SDF/MSDF outlining.
    #[allow(clippy::too_many_arguments)]
    fn emit_glyph_quads(
        &mut self,
        run: &GlyphRun,
        clip: &ClipState,
        shift: Point,
        fill_color: [f32; 4],
        stroke_color: [f32; 4],
        stroke_px: f32,
        max_sdf_px: f32,
        screen_range: f32,
    ) {
        let visible = clip
            .scissor
            .intersection(clip.shape)
            .intersection(clip.region);
        let scale = self.scale;

        let mut push_pass =
            |offset: Point, color: [f32; 4], border: [f32; 4], px: f32, ring: bool| {
                for glyph in &run.glyphs {
                    let key = glyph_key(run.font, glyph.glyph, run.kind);

                    // A glyph with no field (a space) or none yet has nothing to draw.
                    let Some(placement) = self.glyphs.get(&key) else {
                        continue;
                    };

                    let (x, y, width, height) = placement.quad(run.size);
                    let area = Rect::new(
                        glyph.x + offset.x + x,
                        glyph.y + offset.y + y,
                        width,
                        height,
                    );
                    let rect = self.pixels(area, clip);

                    if !rect.intersects(visible) {
                        continue;
                    }

                    let slot = placement.slot;
                    let mut quad = self.instance(Kind::Glyph, rect, clip);

                    quad.shape = [
                        slot.x as f32,
                        slot.y as f32,
                        (slot.x + slot.width) as f32,
                        (slot.y + slot.height) as f32,
                    ];
                    quad.color = color;
                    quad.border_color = border;
                    quad.params[0] = screen_range;
                    quad.params[2] = px;
                    quad.params[3] = if ring { 1.0 } else { 0.0 };

                    self.push(quad, Some(Source::Atlas));
                }
            };

        if stroke_px > max_sdf_px && stroke_px > 0.0 && stroke_color[3] > 0.0 {
            let sdf_expand = max_sdf_px.max(0.0);
            let extra_px = (stroke_px - sdf_expand).min(32.0 * scale);
            let steps: usize = if extra_px <= 2.0 { 8 } else { 16 };
            let ring_expand = sdf_expand.max(0.001);

            for step in 0..steps {
                let angle = step as f32 * std::f32::consts::TAU / steps as f32;
                let offset = Point::new(
                    shift.x + angle.cos() * extra_px / scale,
                    shift.y + angle.sin() * extra_px / scale,
                );

                push_pass(offset, [0.0; 4], stroke_color, ring_expand, true);
            }

            push_pass(shift, fill_color, stroke_color, sdf_expand, false);
        } else {
            push_pass(shift, fill_color, stroke_color, stroke_px, false);
        }
    }

    /// A run of glyphs: one quad per glyph, each sampling its field from the atlas, with optional
    /// drop shadow and SDF/MSDF outline.
    fn glyph_run(&mut self, run: &GlyphRun, clip: &ClipState) {
        if run.size.is_nan() || run.size <= 0.0 || run.glyphs.is_empty() {
            return;
        }

        let stroke = run
            .stroke
            .filter(|s| s.color.a > 0.0 && s.width.is_finite() && s.width > 0.0);
        let shadow = run.shadow.filter(|s| s.color.a > 0.0);

        if run.color.a <= 0.0 && stroke.is_none() && shadow.is_none() {
            return;
        }

        // How many pixels one field pixel covers. The shader turns the field's distances into
        // coverage over a ramp of this many screen pixels.
        let per_field_pixel = run.size * self.scale / FIELD_EM_PIXELS;
        let screen_range = FIELD_RANGE * per_field_pixel;
        let max_sdf_px = ((FIELD_RANGE * 0.5 - 0.5) * per_field_pixel).max(0.0);
        let stroke_px = stroke.map_or(0.0, |s| (s.width * self.scale).min(32.0 * self.scale));

        if let Some(shadow) = shadow {
            let shadow_radius = if shadow.radius.is_finite() {
                shadow.radius.max(0.0)
            } else {
                0.0
            };
            let dx = if shadow.x.is_finite() { shadow.x } else { 0.0 };
            let dy = if shadow.y.is_finite() { shadow.y } else { 0.0 };
            let shadow_sigma = if self.effects == Effects::Full {
                shadow_radius * self.scale / 2.0
            } else {
                0.0
            };
            let shadow_color = shadow.color.to_linear_premultiplied();

            if shadow_sigma <= 0.0 {
                let stroke_shadow = if stroke.is_some() {
                    shadow_color
                } else {
                    [0.0; 4]
                };

                self.emit_glyph_quads(
                    run,
                    clip,
                    Point::new(dx, dy),
                    shadow_color,
                    stroke_shadow,
                    stroke_px,
                    max_sdf_px,
                    screen_range,
                );
            } else {
                let shadow_margin = (4.0 * shadow_sigma).ceil().min(2048.0) + 2.0;
                let shadow_move = (dx * self.scale, dy * self.scale);
                let own = self.pixels(run.bounds, clip).outset(stroke_px + 2.0);
                let whole = own.outset(shadow_margin);
                let visible = clip
                    .scissor
                    .intersection(clip.shape)
                    .intersection(clip.region);
                let reach = shadow_margin + shadow_move.0.abs().max(shadow_move.1.abs());
                let bounds = whole.intersection(visible.outset(reach));

                if !bounds.is_empty() {
                    let (x0, y0) = (bounds.min_x().floor(), bounds.min_y().floor());
                    let (x1, y1) = (bounds.max_x().ceil(), bounds.max_y().ceil());
                    let extent = Rect::new(x0, y0, x1 - x0, y1 - y0);
                    let size = (extent.width as u32, extent.height as u32);
                    let inside = Rect::new(0.0, 0.0, extent.width, extent.height);
                    let inner = ClipState {
                        shape: inside,
                        radii: [0.0; 4],
                        scissor: inside,
                        shift: clip.shift,
                        origin: Point::new(clip.origin.x + x0, clip.origin.y + y0),
                        image: inside,
                        region: inside,
                        tileable: false,
                    };
                    let id = self.next_layer;
                    self.next_layer += 1;
                    let outer = std::mem::take(&mut self.current);
                    let white = Color::WHITE.to_linear_premultiplied();
                    let stroke_white = if stroke.is_some() { white } else { [0.0; 4] };

                    self.emit_glyph_quads(
                        run,
                        &inner,
                        Point::default(),
                        white,
                        stroke_white,
                        stroke_px,
                        max_sdf_px,
                        screen_range,
                    );

                    let batch = std::mem::replace(&mut self.current, outer);
                    self.finished.push(Pass {
                        layer: Some(id),
                        size,
                        mask: None,
                        inner_shadow_blur: None,
                        shadow_blur: Some(shadow_sigma),
                        blur: None,
                        batch: QuadBatch {
                            unsupported: 0,
                            ..batch
                        },
                    });

                    let factor = downsample_factor(shadow_sigma) as f32;
                    let mut quad = self.instance(
                        Kind::LayerShadow,
                        extent.translated(shadow_move.0, shadow_move.1),
                        clip,
                    );
                    quad.shape = [0.0, 0.0, extent.width / factor, extent.height / factor];
                    quad.color = shadow_color;
                    self.push(quad, Some(Source::LayerShadow(id)));
                }
            }
        }

        if run.color.a > 0.0 || stroke.is_some() {
            let color = run.color.to_linear_premultiplied();
            let stroke_color = stroke.map_or([0.0; 4], |s| s.color.to_linear_premultiplied());

            self.emit_glyph_quads(
                run,
                clip,
                Point::default(),
                color,
                stroke_color,
                stroke_px,
                max_sdf_px,
                screen_range,
            );
        }
    }

    fn push(&mut self, quad: QuadInstance, source: Option<Source>) {
        self.push_reading(quad, source, None);
    }

    fn push_reading(
        &mut self,
        quad: QuadInstance,
        source: Option<Source>,
        reader: Option<ReaderSpec>,
    ) {
        self.current.instances.push(quad);
        self.current.sources.push(source);
        self.current.readers.push(reader);
    }

    /// The part of the image a backdrop of blur `sigma` over `rect` reads, aligned to whole pixels.
    fn backdrop_region(&self, rect: Rect, sigma: f32, clip: &ClipState) -> Rect {
        let reach = if sigma > 0.0 {
            (4.0 * sigma).ceil().min(2048.0) + 2.0
        } else {
            0.0
        };
        let wide = rect.outset(reach).intersection(clip.image);
        let (x0, y0) = (wide.min_x().floor(), wide.min_y().floor());
        Rect::new(x0, y0, wide.max_x().ceil() - x0, wide.max_y().ceil() - y0)
    }

    /// What a backdrop fill reads, and the shader values that find it again.
    fn backdrop(
        &mut self,
        fill: &BackdropFill,
        rect: Rect,
        quad: &mut QuadInstance,
        clip: &ClipState,
    ) -> Option<ReaderSpec> {
        let blur = if fill.blur.is_finite() {
            fill.blur.max(0.0)
        } else {
            0.0
        };
        let noise = if fill.noise.is_finite() {
            fill.noise.max(0.0)
        } else {
            0.0
        };
        let brightness = if fill.brightness.is_finite() {
            fill.brightness
        } else {
            0.0
        };
        let sigma = blur * self.scale / 2.0;
        let region = self.backdrop_region(rect, sigma, clip);
        if region.is_empty() {
            return None;
        }
        let factor = if sigma > 0.0 {
            downsample_factor(sigma)
        } else {
            1
        } as f32;
        quad.params[2] = Paint::Backdrop as u32 as f32;
        quad.gradient = [region.x, region.y, factor, noise];
        if fill.saturation != 1.0 || brightness != 0.0 {
            // Saturation first, then brightness added to each colour channel.
            let mut matrix = ColorMatrix::saturation(fill.saturation).0;
            matrix[4] = brightness;
            matrix[9] = brightness;
            matrix[14] = brightness;
            quad.params[3] = self.push_matrix(&ColorMatrix(matrix)) as f32 + 1.0;
        }
        Some(ReaderSpec { region, sigma })
    }

    fn commands(&mut self, commands: &[Command], clip: &ClipState) {
        for command in commands {
            match command {
                Command::Rect(c) => self.rect(c, clip),
                Command::BoxShadow(c) => self.box_shadow(c, clip),
                Command::InnerShadow(c) => self.inner_shadow(c, clip),
                Command::Image(c) => self.image(c, clip),
                Command::Path(c) => self.path(c, clip),
                Command::Layer(c) => self.layer(c, clip),
                Command::Clip(c) => {
                    let rect = self.pixels(c.rect, clip);
                    self.clipped(
                        rect,
                        radii_in_pixels(c.radii, self.scale, rect),
                        clip,
                        clip.shift,
                        &c.children,
                    );
                }
                Command::Scroll(c) => self.scroll(c, clip),
                Command::Glyphs(run) => self.glyph_run(run, clip),
                Command::Video(c) => self.video(c, clip),
            }
        }
    }

    fn clipped(
        &mut self,
        rect: Rect,
        radii: [f32; 4],
        outer: &ClipState,
        shift: Point,
        children: &[Command],
    ) {
        if let Some(inner) = child_clip(rect, radii, outer, shift) {
            self.commands(children, &inner);
        }
    }

    /// A scroll view: its content, moved by the offset in whole pixels and clipped to the viewport,
    /// drawn from tiles when it can be and directly otherwise.
    fn scroll(&mut self, scroll: &Scroll, clip: &ClipState) {
        let viewport = self.pixels(scroll.viewport, clip);

        // Whole window pixels, so a scrolled frame matches a full redraw.
        let s = self.scale;
        let whole = |v: f32| (v * s).round() / s;
        let shift = Point::new(
            clip.shift.x - whole(scroll.offset.x),
            clip.shift.y - whole(scroll.offset.y),
        );

        let Some(inner) = child_clip(viewport, [0.0; 4], clip, shift) else {
            return;
        };

        match self.tile_grid(scroll, &inner) {
            Some(grid) => self.tiled(scroll, &grid, &inner),
            None => self.commands(&scroll.children, &inner),
        }
    }

    /// The tiles a scroll view shows, when it is drawn from tiles. `None` for a scroll view that is
    /// drawn directly: one that is not in the window's own pass, shares its id, reads what is
    /// behind it, or sits at a fraction of a pixel.
    fn tile_grid(&self, scroll: &Scroll, inner: &ClipState) -> Option<TileGrid> {
        let s = self.scale;
        let tileable = self.tiles.is_some()
            && inner.tileable
            && s > 0.0
            && !self
                .direct
                .is_some_and(|direct| direct.contains(&scroll.id))
            && !reads_behind(&scroll.children);

        if !tileable {
            return None;
        }

        // Content pixels sit on window pixels only when the shift is a whole number of them.
        let (sx, sy) = (inner.shift.x * s, inner.shift.y * s);
        let whole = |v: f32| (v - v.round()).abs() <= 0.001;

        if !whole(sx) || !whole(sy) {
            return None;
        }

        // Past this a pixel is no longer exact in an f32, and tile numbers would grow without end.
        if sx.abs() > MOST_SHIFT || sy.abs() > MOST_SHIFT {
            return None;
        }

        let shift = Point::new(sx.round() - inner.origin.x, sy.round() - inner.origin.y);

        // What shows of the viewport, in the content's pixels.
        let shown = inner
            .shape
            .intersection(inner.scissor)
            .intersection(inner.region)
            .translated(-shift.x, -shift.y);

        if shown.is_empty() {
            return None;
        }

        let side = TILE_SIDE as f32;
        let first = (
            (shown.min_x() / side).floor() as i32,
            (shown.min_y() / side).floor() as i32,
        );
        let last = (
            (shown.max_x() / side).ceil() as i32 - 1,
            (shown.max_y() / side).ceil() as i32 - 1,
        );
        let count = i64::from(last.0 - first.0 + 1) * i64::from(last.1 - first.1 + 1);

        // A view so large that its tiles would be a burden is drawn directly.
        (count <= MOST_TILES).then_some(TileGrid { shift, first, last })
    }

    fn tiled(&mut self, scroll: &Scroll, grid: &TileGrid, inner: &ClipState) {
        if self.ahead.is_some() {
            self.tiles_ahead(scroll, grid);

            return;
        }

        // Every tile draws all of the content, so what it cannot draw is counted once, not per tile.
        let mut unsupported = 0;

        for y in grid.first.1..=grid.last.1 {
            for x in grid.first.0..=grid.last.0 {
                let key = TileKey::new(scroll.id, x, y, self.scale);
                let kept = self.tiles.as_mut().is_some_and(|tiles| tiles.is_kept(key));

                let layer = self.next_layer;
                self.next_layer += 1;

                if !kept {
                    unsupported = unsupported.max(self.draw_tile(scroll, layer, key, false));
                }

                self.tile_uses.push(TileUse {
                    layer,
                    key,
                    drawn: !kept,
                    ahead: false,
                });

                let place = Rect::new(
                    grid.shift.x + (x * TILE_SIDE as i32) as f32,
                    grid.shift.y + (y * TILE_SIDE as i32) as f32,
                    TILE_SIDE as f32,
                    TILE_SIDE as f32,
                );

                // Copied texel for texel, clipped to what the viewport shows.
                let mut quad = self.instance(Kind::Layer, place, inner);
                quad.shape = [0.0, 0.0, TILE_SIDE as f32, TILE_SIDE as f32];
                quad.color = [0.0, 0.0, 0.0, 1.0];
                quad.params[3] = 1.0;

                self.push(quad, Some(Source::Layer(layer)));
            }
        }

        self.current.unsupported += unsupported;
    }

    /// Adds the pass that draws one tile of a scroll view's content, whole, and returns how many
    /// commands in it cannot be drawn yet.
    fn draw_tile(&mut self, scroll: &Scroll, layer: u32, key: TileKey, ahead: bool) -> usize {
        let passes_before = self.finished.len();
        let side = TILE_SIDE as f32;
        let inside = Rect::new(0.0, 0.0, side, side);

        let tile = ClipState {
            shape: inside,
            radii: [0.0; 4],
            scissor: inside,
            shift: Point::default(),
            origin: Point::new(key.x as f32 * side, key.y as f32 * side),
            image: inside,
            region: inside,
            tileable: false,
        };

        let outer = std::mem::take(&mut self.current);

        self.commands(&scroll.children, &tile);

        let batch = std::mem::replace(&mut self.current, outer);

        let unsupported = batch.unsupported;

        self.finished.push(Pass {
            layer: Some(layer),
            size: (TILE_SIDE, TILE_SIDE),
            batch: QuadBatch {
                unsupported: 0,
                ..batch
            },
            ..Pass::default()
        });

        // A tile drawn ahead of time is all that is wanted of its frame.
        if ahead {
            let passes = self.finished.split_off(passes_before);

            self.ahead_passes.extend(passes);
        }

        unsupported
    }

    /// Plans the tiles one tile outside what a scroll view shows, where its content reaches and
    /// they are not kept, while the plan may still draw tiles ahead of time.
    fn tiles_ahead(&mut self, scroll: &Scroll, grid: &TileGrid) {
        let s = self.scale;
        let side = TILE_SIDE as f32;
        let bounds = content_bounds(scroll, s);
        // The bounds reach a point past what is drawn, for anti-aliasing; a tile holding only that
        // is not worth drawing ahead.
        let content = Rect::new(
            (bounds.x + 1.0) * s,
            (bounds.y + 1.0) * s,
            (bounds.width - 2.0) * s,
            (bounds.height - 2.0) * s,
        );

        for y in grid.first.1 - 1..=grid.last.1 + 1 {
            for x in grid.first.0 - 1..=grid.last.0 + 1 {
                let shown = (grid.first.0..=grid.last.0).contains(&x)
                    && (grid.first.1..=grid.last.1).contains(&y);

                if shown {
                    continue;
                }

                if self.ahead == Some(0) {
                    return;
                }

                let place = Rect::new(x as f32 * side, y as f32 * side, side, side);

                if place.intersection(content).is_empty() {
                    continue;
                }

                let key = TileKey::new(scroll.id, x, y, s);
                let present = self.tiles.as_mut().is_some_and(|t| t.is_present(key));

                if present {
                    continue;
                }

                let layer = self.next_layer;
                self.next_layer += 1;

                self.draw_tile(scroll, layer, key, true);
                self.tile_uses.push(TileUse {
                    layer,
                    key,
                    drawn: true,
                    ahead: true,
                });
                self.ahead = self.ahead.map(|left| left - 1);
            }
        }
    }
}

/// Where a frame goes in `rect`: as large as fits it, or as small as covers it, in the middle.
fn fitted(rect: Rect, frame: &VideoFrame, mode: ContentMode) -> Rect {
    let (frame_w, frame_h) = (frame.width as f32, frame.height as f32);
    let (across, down) = (rect.width / frame_w, rect.height / frame_h);

    let scale = match mode {
        ContentMode::Fit => across.min(down),
        ContentMode::Fill => across.max(down),
    };

    let (width, height) = (frame_w * scale, frame_h * scale);

    Rect::new(
        rect.x + (rect.width - width) / 2.0,
        rect.y + (rect.height - height) / 2.0,
        width,
        height,
    )
}

/// Whether two rectangles are the same to within a hundredth of a pixel.
fn same_rect(a: Rect, b: Rect) -> bool {
    let close = |x: f32, y: f32| (x - y).abs() < 0.01;

    close(a.x, b.x) && close(a.y, b.y) && close(a.width, b.width) && close(a.height, b.height)
}

/// The clip of what is inside `rect`, in the clip `outer`; `None` when nothing of it can show.
///
/// Only one shape is analytic (rounded in the shader) and the rest is a scissor rectangle, as in the
/// C++ (`push_clip` of its frame plan). A square clip only narrows the scissor, so the enclosing
/// rounded shape stays; a rounded clip becomes the shape, with the enclosing shape's rectangle
/// joining the scissor, unless it holds the enclosing rounded shape (the same rectangle too), which
/// then stays. That is an approximation where both are rounded: the enclosing corners are cut as its
/// rectangle, or the new clip's corners are not cut, near a corner they share.
fn child_clip(rect: Rect, radii: [f32; 4], outer: &ClipState, shift: Point) -> Option<ClipState> {
    let enclosed = outer.scissor.intersection(outer.shape);

    // Content clipped to an empty shape draws nothing.
    if rect.is_empty() || enclosed.intersection(rect).is_empty() {
        return None;
    }

    if radii == [0.0; 4] {
        return Some(ClipState {
            scissor: outer.scissor.intersection(rect),
            shift,
            ..*outer
        });
    }

    let outer_is_rounded = outer.radii != [0.0; 4];

    if outer_is_rounded && same_rect(rect.intersection(outer.shape), outer.shape) {
        return Some(ClipState { shift, ..*outer });
    }

    Some(ClipState {
        shape: rect,
        radii,
        scissor: enclosed,
        shift,
        ..*outer
    })
}

/// The most tiles one scroll view is drawn from.
const MOST_TILES: i64 = 400;

/// The furthest a scroll view's content may sit from the window, in pixels, and still be drawn
/// from tiles.
const MOST_SHIFT: f32 = 8.0e6;

/// The tiles a scroll view shows.
struct TileGrid {
    /// Where the content's pixels land in the pass, in whole pixels.
    shift: Point,
    /// The first and last tile, by column and row.
    first: (i32, i32),
    last: (i32, i32),
}

/// Whether anything in `commands` reads what is drawn behind it, which a tile of its own cannot
/// show: a backdrop fill, or a layer blended with a mode.
fn reads_behind(commands: &[Command]) -> bool {
    crate::display::any_command(commands, &mut |command| match command {
        Command::Rect(c) => matches!(c.fill, ShapeStyle::Backdrop(_)),
        Command::Path(c) => matches!(c.fill, ShapeStyle::Backdrop(_)),
        Command::Layer(c) => c.blend != BlendMode::Normal,
        _ => false,
    })
}

/// The passes that draw `scene`. Commands the quad pipeline cannot draw yet are counted, not drawn.
pub fn build_plan(scene: &Scene, effects: Effects, glyphs: &GlyphPlacements) -> Plan {
    build_plan_in(scene, effects, glyphs, None)
}

/// Like [`build_plan`], drawing only inside `region` (in window pixels) when given: layers, masks
/// and paths are made for that part alone.
pub fn build_plan_in(
    scene: &Scene,
    effects: Effects,
    glyphs: &GlyphPlacements,
    region: Option<Rect>,
) -> Plan {
    build_plan_tiled(scene, effects, glyphs, region, None)
}

/// How scroll views are drawn from tiles.
pub struct TileOptions<'a> {
    /// Which tiles are already kept.
    pub lookup: &'a mut dyn TileLookup,
    /// Scroll ids that are drawn directly, whatever else.
    pub direct: &'a HashSet<u64>,
}

/// Like [`build_plan_in`]. With `tiles`, scroll views are composited from tiles, and only the tiles
/// that are not kept get passes of their own; without, their content is drawn directly.
pub fn build_plan_tiled<'a>(
    scene: &Scene,
    effects: Effects,
    glyphs: &'a GlyphPlacements,
    region: Option<Rect>,
    tiles: Option<TileOptions<'a>>,
) -> Plan {
    build_plan_framed(scene, effects, glyphs, region, tiles, None, None)
}

/// Like [`build_plan_tiled`], drawing video commands from `videos`, the frames taken for the whole
/// frame of the window. Without them video cannot be drawn, and is counted as unsupported.
pub fn build_plan_framed<'a>(
    scene: &Scene,
    effects: Effects,
    glyphs: &'a GlyphPlacements,
    region: Option<Rect>,
    tiles: Option<TileOptions<'a>>,
    videos: Option<&'a VideoFrames>,
    pixels: Option<(u32, u32)>,
) -> Plan {
    let (lookup, direct) = match tiles {
        Some(options) => (Some(options.lookup), Some(options.direct)),
        None => (None, None),
    };
    // A scale that is not a positive number draws an empty window.
    let s = if scene.scale.is_finite() && scene.scale > 0.0 {
        scene.scale
    } else {
        0.0
    };
    let window = window_rect(scene, s, pixels);
    let mut builder = Builder {
        glyphs,
        scale: s,
        effects,
        current: QuadBatch::default(),
        finished: Vec::new(),
        next_layer: 0,
        tiles: lookup,
        direct,
        videos,
        tile_uses: Vec::new(),
        ahead: None,
        ahead_passes: Vec::new(),
    };
    let clip = ClipState {
        shape: window,
        radii: [0.0; 4],
        scissor: window,
        shift: Point::default(),
        origin: Point::default(),
        image: window,
        region: region.map_or(window, |r| r.intersection(window)),
        tileable: true,
    };
    builder.commands(&scene.commands, &clip);
    let mut passes = builder.finished;
    passes.push(Pass {
        layer: None,
        size: (window.width as u32, window.height as u32),
        blur: None,
        shadow_blur: None,
        inner_shadow_blur: None,
        mask: None,
        batch: builder.current,
    });
    Plan {
        passes,
        tiles: builder.tile_uses,
    }
}

/// The plan for drawing up to `most` of the tiles one tile outside what `scene`'s scroll views
/// show, where their content reaches and they are not kept yet. It draws nothing of the window.
pub fn build_plan_ahead<'a>(
    scene: &Scene,
    effects: Effects,
    glyphs: &'a GlyphPlacements,
    tiles: TileOptions<'a>,
    most: usize,
    videos: Option<&'a VideoFrames>,
    pixels: Option<(u32, u32)>,
) -> Plan {
    let s = if scene.scale.is_finite() && scene.scale > 0.0 {
        scene.scale
    } else {
        0.0
    };
    let window = window_rect(scene, s, pixels);
    let mut builder = Builder {
        glyphs,
        scale: s,
        effects,
        current: QuadBatch::default(),
        finished: Vec::new(),
        next_layer: 0,
        tiles: Some(tiles.lookup),
        direct: Some(tiles.direct),
        videos,
        tile_uses: Vec::new(),
        ahead: Some(most),
        ahead_passes: Vec::new(),
    };
    let clip = ClipState {
        shape: window,
        radii: [0.0; 4],
        scissor: window,
        shift: Point::default(),
        origin: Point::default(),
        image: window,
        region: window,
        tileable: true,
    };

    builder.commands(&scene.commands, &clip);

    Plan {
        passes: builder.ahead_passes,
        tiles: builder.tile_uses,
    }
}

/// The window's image: `pixels` when the window has told its size, else the scene's size in points
/// scaled and rounded up. A scale that is not a positive number gives an empty window.
fn window_rect(scene: &Scene, scale: f32, pixels: Option<(u32, u32)>) -> Rect {
    if scale <= 0.0 {
        return Rect::default();
    }

    match pixels {
        Some((width, height)) => Rect::new(0.0, 0.0, width as f32, height as f32),
        None => Rect::new(
            0.0,
            0.0,
            (scene.size.width * scale).ceil(),
            (scene.size.height * scale).ceil(),
        ),
    }
}

/// The colour the window is cleared to, as linear premultiplied.
pub fn clear_color(background: Color) -> [f32; 4] {
    background.to_linear_premultiplied()
}

//! Images: an icon of an icon set, which is a glyph of the font of the set, and the label that has
//! one.

use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::events::contains;
use crate::graphics::effects::{AnchorOptions, EffectsExt, ReducedMotionKey};
use crate::graphics::icons::resolve;
use crate::graphics::paint::DisplayList;
use crate::graphics::raster::{
    DecodedFrame, DecodedImage, ImageAsset, ImageLimits, ImageLoopCount, ImageSource, load_asset,
};
use crate::layout::Layout;
use crate::layout::modifiers::ContentMode;
use crate::stacks::{HStack, ZStack};
use crate::styles::theme::ForegroundKey;
use crate::text::font::{Font, FontKey};
use crate::text::{Text, TextAlignment};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, View};
use crate::view::{LowerContext, ViewNode};
use elg_animation::frame_time;
use elg_core::throw_usage;
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_paint::{Color, UnitPoint};
pub use elg_render::display::ImageInterpolation;
use elg_render::display::{Command, ImageCommand};
use std::rc::Rc;
use std::sync::Arc;

/// How a raster picture's colours are drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ImageRenderingMode {
    /// Draw the image with its original pixel colours.
    #[default]
    Original,
    /// Treat the image as a monochrome alpha mask tinted by the environment's foreground colour.
    Template,
}

/// Epsilon in seconds for frame boundary comparisons to avoid floating-point double wakeups.
const FRAME_EPSILON: f64 = 1e-6;

/// What an image is of.
enum Kind {
    Icon {
        family: String,
        layers: Vec<(String, f32)>,
    },
    Raster {
        source: ImageSource,
        scale: f32,
        limits: ImageLimits,
        resizable: bool,
        interpolation: ImageInterpolation,
        rendering_mode: ImageRenderingMode,
        crop: Option<Prop<Rect>>,
        content_mode: Option<ContentMode>,
        content_position: UnitPoint,
        playing: Prop<bool>,
    },
}

/// An image: an icon of an icon set, which is a glyph of the font of the set, or a picture from a
/// file or from encoded data.
///
/// An icon is named as `phosphor.heart`, or `heart` in the default set, with a variant at the end:
/// `heart.fill`. It takes the size and weight of the font around it, and the foreground colour,
/// and sits on the baseline of the text next to it.
///
/// A picture is PNG (including animated APNG), JPEG, GIF (including animated GIF), BMP, TIFF, ICO
/// or WebP (including animated WebP), upright by its EXIF orientation. It is as large as its pixels
/// say, divided by `scale`, unless it is resizable or given a `content_mode`. It is read and its
/// size known at once and decoded in the background; until then nothing is drawn.
pub struct Image {
    kind: Kind,
}

#[crate::dot_helpers]
impl Image {
    /// The icon of the name.
    ///
    /// Panics with a usage error when there is no such icon or set; the message has the names
    /// that are nearest to it.
    pub fn system(name: &str) -> Self {
        match resolve(name) {
            Ok(icon) => Self {
                kind: Kind::Icon {
                    family: icon.family,
                    layers: icon.layers,
                },
            },
            Err(error) => throw_usage(error.to_string()),
        }
    }

    fn raster(source: ImageSource) -> Self {
        Self {
            kind: Kind::Raster {
                source,
                scale: 1.0,
                limits: ImageLimits::default(),
                resizable: false,
                interpolation: ImageInterpolation::Linear,
                rendering_mode: ImageRenderingMode::Original,
                crop: None,
                content_mode: None,
                content_position: UnitPoint::CENTER,
                playing: Prop::Value(true),
            },
        }
    }

    /// The picture of a source: a file, or encoded data.
    pub fn source(source: impl Into<ImageSource>) -> Self {
        Self::raster(source.into())
    }

    /// The picture in a file.
    pub fn file(path: impl Into<std::path::PathBuf>) -> Self {
        Self::raster(ImageSource::File(path.into()))
    }

    /// The picture in encoded data.
    pub fn data(data: impl Into<std::sync::Arc<[u8]>>) -> Self {
        Self::raster(ImageSource::Data(data.into()))
    }

    /// How many pixels of a picture make a point; below 1 counts as 1.
    pub fn scale(mut self, scale: impl Number) -> Self {
        let scale = scale.to_f32();
        if let Kind::Raster { scale: own, .. } = &mut self.kind {
            *own = if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            };
        }

        self
    }

    /// The most pixels a picture may have, which is checked before it is decoded; 0 is the default
    /// of 2^27.
    pub fn max_pixels(mut self, max_pixels: u64) -> Self {
        if let Kind::Raster { limits, .. } = &mut self.kind {
            *limits = ImageLimits::new(max_pixels, limits.max_side);
        }

        self
    }

    /// The longest side a picture is decoded at: a larger one is scaled down while it is decoded,
    /// and its size in points does not change; 0 is the default of 8192.
    pub fn max_side(mut self, max_side: u32) -> Self {
        if let Kind::Raster { limits, .. } = &mut self.kind {
            *limits = ImageLimits::new(limits.max_pixels, max_side);
        }

        self
    }

    /// The picture takes the size it is proposed, and its own size where none is.
    ///
    /// Panics with a usage error for an icon, which is sized by the font.
    pub fn resizable(mut self) -> Self {
        match &mut self.kind {
            Kind::Raster { resizable, .. } => *resizable = true,
            Kind::Icon { .. } => throw_usage(
                "resizable() applies to Images of files and data (icons size with .font())",
            ),
        }

        self
    }

    /// How texels of a raster picture are sampled when scaled: linearly (smooth, the default) or
    /// nearest-neighbour (crisp pixels for pixel art, sprites, and QR codes).
    pub fn interpolation(mut self, interpolation: impl Into<ImageInterpolation>) -> Self {
        let interpolation = interpolation.into();
        if let Kind::Raster {
            interpolation: own, ..
        } = &mut self.kind
        {
            *own = interpolation;
        }

        self
    }

    /// Whether a raster picture is drawn with its original colours (`Original`, the default) or as
    /// a monochrome alpha mask tinted by the environment's foreground colour (`Template`).
    pub fn rendering_mode(mut self, mode: impl Into<ImageRenderingMode>) -> Self {
        let mode = mode.into();
        if let Kind::Raster {
            rendering_mode: own,
            ..
        } = &mut self.kind
        {
            *own = mode;
        }

        self
    }

    /// Displays only a sub-rectangle of a raster picture, in normalized UV coordinates (`0..=1`
    /// along each axis), such as a tile from a sprite sheet.
    pub fn crop(mut self, uv: impl IntoProp<Rect>) -> Self {
        let uv = uv.into_prop();
        if let Kind::Raster { crop, .. } = &mut self.kind {
            *crop = Some(uv);
        }

        self
    }

    /// Fits or fills a raster picture inside its proposed frame while keeping its aspect ratio,
    /// anchored at the centre (CSS `object-fit: contain | cover`).
    pub fn content_mode(mut self, mode: impl Into<ContentMode>) -> Self {
        let mode = mode.into();
        if let Kind::Raster {
            content_mode: own, ..
        } = &mut self.kind
        {
            *own = Some(mode);
        }

        self
    }

    /// Fits or fills a raster picture inside its proposed frame with a focal anchor point
    /// (CSS `object-fit` + `object-position`, e.g. `.content_mode(.fill, anchor: .top)`).
    pub fn content_mode_with(
        mut self,
        mode: impl Into<ContentMode>,
        options: impl FnOnce(AnchorOptions) -> AnchorOptions,
    ) -> Self {
        let mode = mode.into();
        let options = options(AnchorOptions::default());
        if let Kind::Raster {
            content_mode: own,
            content_position,
            ..
        } = &mut self.kind
        {
            *own = Some(mode);
            *content_position = options.anchor;
        }

        self
    }

    /// Focal alignment point (`object-position`) used with [`Self::content_mode`]; defaults to
    /// [`UnitPoint::CENTER`].
    pub fn content_position(mut self, anchor: impl Into<UnitPoint>) -> Self {
        let anchor = anchor.into();
        if let Kind::Raster {
            content_position, ..
        } = &mut self.kind
        {
            *content_position = anchor;
        }

        self
    }

    /// Controls playback of an animated raster image (GIF, animated WebP, APNG). Defaults to
    /// `true`; pausing holds the current frame with zero idle wakeups.
    pub fn playing(mut self, playing: impl IntoProp<bool>) -> Self {
        let playing = playing.into_prop();
        if let Kind::Raster { playing: own, .. } = &mut self.kind {
            *own = playing;
        }

        self
    }
}

/// A layer of an icon: one glyph, in its font, in the size and weight of the environment.
fn icon_layer(family: &str, glyph: &str, opacity: f32) -> View {
    let family = family.to_owned();
    let glyph = Text::new(glyph.to_owned())
        .font(Prop::from_environment(move |environment| {
            let font = environment.get::<FontKey>();

            Font::custom(family.clone(), font.size(), font.font_weight())
        }))
        .foreground_style(Prop::from_environment(|environment| {
            environment.get::<ForegroundKey>()
        }))
        .line_limit(1)
        .multiline_text_alignment(TextAlignment::Center)
        .into_view();

    if opacity < 1.0 {
        glyph.opacity(opacity)
    } else {
        glyph
    }
}

impl IntoView for Image {
    fn into_view(self) -> View {
        match self.kind {
            // A two-tone icon is its layers on each other, each at its own opacity.
            Kind::Icon { family, layers } => match layers.as_slice() {
                [(glyph, opacity)] => icon_layer(&family, glyph, *opacity),
                layers => ZStack::new()
                    .children(
                        layers
                            .iter()
                            .map(|(glyph, opacity)| icon_layer(&family, glyph, *opacity)),
                    )
                    .into_view(),
            },
            Kind::Raster {
                source,
                scale,
                limits,
                resizable,
                interpolation,
                rendering_mode,
                crop,
                content_mode,
                content_position,
                playing,
            } => View::new(RasterNode {
                source,
                scale,
                limits,
                resizable,
                interpolation,
                rendering_mode,
                crop,
                content_mode,
                content_position,
                playing,
            }),
        }
    }
}

/// Clamps an optional crop UV rect to `[0, 1]`; returns `None` when the resulting region is empty
/// or non-finite.
fn resolved_uv(crop: Option<Rect>) -> Option<Rect> {
    let Some(uv) = crop else {
        return Some(Rect::new(0.0, 0.0, 1.0, 1.0));
    };

    if !(uv.x.is_finite() && uv.y.is_finite() && uv.width.is_finite() && uv.height.is_finite()) {
        return None;
    }

    let x0 = uv.x.clamp(0.0, 1.0);
    let y0 = uv.y.clamp(0.0, 1.0);
    let x1 = (uv.x + uv.width).clamp(0.0, 1.0);
    let y1 = (uv.y + uv.height).clamp(0.0, 1.0);
    let width = x1 - x0;
    let height = y1 - y0;

    (width > 0.0 && height > 0.0).then_some(Rect::new(x0, y0, width, height))
}

fn clamp_anchor(anchor: UnitPoint) -> (f32, f32) {
    let x = if anchor.x.is_finite() {
        anchor.x.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let y = if anchor.y.is_finite() {
        anchor.y.clamp(0.0, 1.0)
    } else {
        0.5
    };

    (x, y)
}

/// Computes `(draw_rect, draw_uv)` for a raster image placed into `frame` with optional
/// `content_mode` and focal `anchor`.
fn fitted_image_placement(
    frame: Rect,
    natural: Size,
    base_uv: Rect,
    mode: Option<ContentMode>,
    anchor: UnitPoint,
) -> Option<(Rect, Rect)> {
    if frame.is_empty() {
        return None;
    }

    let Some(mode) = mode else {
        return Some((frame, base_uv));
    };

    if !(natural.width > 0.0
        && natural.height > 0.0
        && natural.width.is_finite()
        && natural.height.is_finite())
    {
        return None;
    }

    let (ax, ay) = clamp_anchor(anchor);
    let scale_x = frame.width / natural.width;
    let scale_y = frame.height / natural.height;

    match mode {
        ContentMode::Fit => {
            let scale = scale_x.min(scale_y);
            let width = natural.width * scale;
            let height = natural.height * scale;
            let x = frame.x + (frame.width - width) * ax;
            let y = frame.y + (frame.height - height) * ay;

            Some((Rect::new(x, y, width, height), base_uv))
        }
        ContentMode::Fill => {
            let scale = scale_x.max(scale_y);
            let drawn_w = natural.width * scale;
            let drawn_h = natural.height * scale;
            let visible_x = (frame.width / drawn_w).clamp(0.0, 1.0);
            let visible_y = (frame.height / drawn_h).clamp(0.0, 1.0);
            let offset_x = (1.0 - visible_x) * ax;
            let offset_y = (1.0 - visible_y) * ay;
            let uv = Rect::new(
                base_uv.x + offset_x * base_uv.width,
                base_uv.y + offset_y * base_uv.height,
                visible_x * base_uv.width,
                visible_y * base_uv.height,
            );

            Some((frame, uv))
        }
    }
}

/// Per-element playback clock for an animated raster image.
#[derive(Default)]
struct PlaybackState {
    frame_index: usize,
    loops_completed: u32,
    finished: bool,
    elapsed_in_frame: f64,
    last_tick: Option<f64>,
}

impl PlaybackState {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn pause(&mut self, now: f64, current_delay: Option<f64>) {
        if let Some(prev) = self.last_tick.take()
            && !self.finished
        {
            let dt = (now - prev).max(0.0);
            self.elapsed_in_frame += dt;
            if let Some(delay) = current_delay {
                self.elapsed_in_frame = self.elapsed_in_frame.min(delay);
            }
        }
    }

    fn pause_for_reduced_motion(&mut self) {
        self.last_tick = None;
    }

    fn resume(&mut self) {
        if self.finished {
            self.reset();
        } else {
            self.last_tick = None;
        }
    }

    /// Advances playback to `now` on the frame clock and returns the timestamp when the next frame
    /// transition is due, or `None` once a finite loop count finishes.
    fn advance(
        &mut self,
        frames: &[DecodedFrame],
        loop_count: ImageLoopCount,
        now: f64,
    ) -> Option<f64> {
        if frames.len() <= 1 || self.finished {
            self.last_tick = None;

            return None;
        }

        if self.frame_index >= frames.len() {
            self.frame_index = 0;
            self.elapsed_in_frame = 0.0;
        }

        let Some(prev) = self.last_tick else {
            self.last_tick = Some(now);
            let remaining = (frames[self.frame_index].delay_secs - self.elapsed_in_frame).max(0.0);

            return Some(now + remaining);
        };

        let dt = (now - prev).max(0.0);
        self.last_tick = Some(now);

        if dt > 0.0 {
            let total_loop: f64 = frames.iter().map(|frame| frame.delay_secs).sum();
            let mut budget = self.elapsed_in_frame + dt;

            // Fast-forward full loops in O(1) when time jumps by multiple loop durations.
            if total_loop > 0.0 && budget >= total_loop * 2.0 {
                let skip_loops = (budget / total_loop).floor() as u64;

                match loop_count {
                    ImageLoopCount::Infinite => {
                        budget -= skip_loops as f64 * total_loop;
                    }
                    ImageLoopCount::Finite(limit) => {
                        let remaining_loops = u64::from(limit.saturating_sub(self.loops_completed));
                        if skip_loops >= remaining_loops {
                            self.frame_index = frames.len() - 1;
                            self.loops_completed = limit;
                            self.elapsed_in_frame = 0.0;
                            self.finished = true;
                            self.last_tick = None;

                            return None;
                        }
                        self.loops_completed += skip_loops as u32;
                        budget -= skip_loops as f64 * total_loop;
                    }
                }
            }

            while budget + FRAME_EPSILON >= frames[self.frame_index].delay_secs {
                budget = (budget - frames[self.frame_index].delay_secs).max(0.0);

                if self.frame_index + 1 < frames.len() {
                    self.frame_index += 1;
                } else {
                    self.loops_completed = self.loops_completed.saturating_add(1);

                    if let ImageLoopCount::Finite(limit) = loop_count
                        && self.loops_completed >= limit
                    {
                        self.frame_index = frames.len() - 1;
                        self.elapsed_in_frame = 0.0;
                        self.finished = true;
                        self.last_tick = None;

                        return None;
                    }

                    self.frame_index = 0;
                }
            }

            self.elapsed_in_frame = budget;
        }

        let remaining = (frames[self.frame_index].delay_secs - self.elapsed_in_frame).max(0.0);

        Some(now + remaining)
    }
}

/// The element of a picture.
struct RasterElement {
    asset: Rc<ImageAsset>,
    scale: f32,
    resizable: bool,
    interpolation: ImageInterpolation,
    tint: Option<Color>,
    crop: Option<Rect>,
    content_mode: Option<ContentMode>,
    content_position: UnitPoint,
    playing: bool,
    reduced_motion: bool,
    decoded: Option<Arc<DecodedImage>>,
    playback: PlaybackState,
}

impl RasterElement {
    fn natural_size(&self) -> Size {
        if self.asset.failed {
            return Size::default();
        }

        let Some(uv) = resolved_uv(self.crop) else {
            return Size::default();
        };

        Size::new(
            (self.asset.info.width as f32 * uv.width) / self.scale,
            (self.asset.info.height as f32 * uv.height) / self.scale,
        )
    }

    fn current_frame_delay(&self) -> Option<f64> {
        let decoded = self.decoded.as_deref()?;

        match decoded {
            DecodedImage::Static(_) => None,
            DecodedImage::Animated { frames, .. } => {
                frames.get(self.playback.frame_index).map(|f| f.delay_secs)
            }
        }
    }

    fn is_actively_animating(&self) -> bool {
        self.decoded
            .as_deref()
            .is_some_and(DecodedImage::is_animated)
            && self.playing
            && !self.reduced_motion
            && !self.playback.finished
    }
}

impl ElementKind for RasterElement {
    fn name(&self) -> &'static str {
        "Image"
    }

    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        info.role = crate::accessibility::AccessRole::Image;
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        if self.interpolation == ImageInterpolation::Nearest {
            out.property("interpolation", "nearest");
        }

        if self.tint.is_some() {
            out.property("rendering_mode", "template");
        }

        if let Some(decoded) = self.decoded.as_deref()
            && decoded.is_animated()
        {
            out.property("frames", decoded.frame_count());
            if self.is_actively_animating() {
                out.badges.animating = true;
            }
        }
    }

    /// Its own size, where a picture that was not read is none; a resizable one or one with
    /// `content_mode` takes what is proposed.
    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        let natural = self.natural_size();

        if self.content_mode.is_some() {
            let finite = |length: Option<f32>| length.filter(|length| length.is_finite());

            return match (finite(proposal.width), finite(proposal.height)) {
                (Some(width), Some(height)) => Size::new(width, height),
                (Some(width), None) => {
                    if natural.width > 0.0 && natural.height > 0.0 {
                        Size::new(width, width * natural.height / natural.width)
                    } else {
                        Size::new(width, 0.0)
                    }
                }
                (None, Some(height)) => {
                    if natural.width > 0.0 && natural.height > 0.0 {
                        Size::new(height * natural.width / natural.height, height)
                    } else {
                        Size::new(0.0, height)
                    }
                }
                (None, None) => natural,
            };
        }

        if self.resizable {
            proposal.replacing_unspecified(natural)
        } else {
            natural
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame = layout.frame_of(id);
        let Some(base_uv) = resolved_uv(self.crop) else {
            return;
        };
        let Some((draw_rect, draw_uv)) = fitted_image_placement(
            frame,
            self.natural_size(),
            base_uv,
            self.content_mode,
            self.content_position,
        ) else {
            return;
        };
        let Some(decoded) = self.decoded.clone() else {
            return;
        };

        let image = match decoded.as_ref() {
            DecodedImage::Static(image) => image.clone(),
            DecodedImage::Animated { frames, loop_count } => {
                if self.reduced_motion {
                    self.playback.last_tick = None;
                    frames[0].image.clone()
                } else if self.playing {
                    if let Some(wake) = self.playback.advance(frames, *loop_count, frame_time()) {
                        list.wake_at(wake);
                    }
                    let index = self.playback.frame_index.min(frames.len() - 1);
                    frames[index].image.clone()
                } else {
                    self.playback.last_tick = None;
                    let index = self.playback.frame_index.min(frames.len() - 1);
                    frames[index].image.clone()
                }
            }
        };

        list.commands.push(Command::Image(ImageCommand {
            rect: draw_rect,
            uv: draw_uv,
            image,
            opacity: 1.0,
            interpolation: self.interpolation,
            tint: self.tint,
        }));
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        _: &mut Vec<ElementId>,
    ) -> bool {
        contains(layout.frame_of(id), point)
    }
}

#[derive(Clone)]
struct DecodedRef(Option<Arc<DecodedImage>>);

impl PartialEq for DecodedRef {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

fn tint_prop(mode: ImageRenderingMode) -> Prop<Option<Color>> {
    match mode {
        ImageRenderingMode::Original => Prop::Value(None),
        ImageRenderingMode::Template => {
            Prop::from_environment(|environment| Some(environment.get::<ForegroundKey>()))
        }
    }
}

fn crop_prop(crop: &Option<Prop<Rect>>) -> Prop<Option<Rect>> {
    match crop {
        None => Prop::Value(None),
        Some(Prop::Value(rect)) => Prop::Value(Some(*rect)),
        Some(prop) => {
            let prop = prop.clone();
            Prop::from_environment(move |environment| Some(prop.get(environment)))
        }
    }
}

struct RasterNode {
    source: ImageSource,
    scale: f32,
    limits: ImageLimits,
    resizable: bool,
    interpolation: ImageInterpolation,
    rendering_mode: ImageRenderingMode,
    crop: Option<Prop<Rect>>,
    content_mode: Option<ContentMode>,
    content_position: UnitPoint,
    playing: Prop<bool>,
}

impl ViewNode for RasterNode {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<RasterNode>())
            .is_some_and(|other| {
                self.source == other.source
                    && self.scale.to_bits() == other.scale.to_bits()
                    && self.limits == other.limits
                    && self.resizable == other.resizable
                    && self.interpolation == other.interpolation
                    && self.rendering_mode == other.rendering_mode
                    && self.crop == other.crop
                    && self.content_mode == other.content_mode
                    && self.content_position.x.to_bits() == other.content_position.x.to_bits()
                    && self.content_position.y.to_bits() == other.content_position.y.to_bits()
                    && self.playing == other.playing
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let asset = load_asset(&self.source, self.limits);
        let id = context.tree().insert(RasterElement {
            asset: asset.clone(),
            scale: self.scale,
            resizable: self.resizable,
            interpolation: self.interpolation,
            tint: None,
            crop: None,
            content_mode: self.content_mode,
            content_position: self.content_position,
            playing: true,
            reduced_motion: false,
            decoded: None,
            playback: PlaybackState::default(),
        });

        // The pixels arrive when they are decoded: the picture is drawn, and is shown then.
        context.bind_as(
            id,
            "decoded",
            Prop::from_fn(move || DecodedRef(asset.decoded.get())),
            |element: &mut RasterElement, decoded| {
                element.decoded = decoded.0;
                element.playback.reset();

                Change::Paint
            },
        );

        context.bind_as(
            id,
            "tint",
            tint_prop(self.rendering_mode),
            |element: &mut RasterElement, tint| {
                if element.tint == tint {
                    return Change::None;
                }

                element.tint = tint;

                Change::Paint
            },
        );

        context.bind_as(
            id,
            "crop",
            crop_prop(&self.crop),
            |element: &mut RasterElement, crop| {
                if element.crop == crop {
                    return Change::None;
                }

                element.crop = crop;

                Change::Layout
            },
        );

        context.bind_as(
            id,
            "playing",
            self.playing.clone(),
            |element: &mut RasterElement, playing| {
                if element.playing == playing {
                    return Change::None;
                }

                element.playing = playing;
                if playing {
                    element.playback.resume();
                } else {
                    let delay = element.current_frame_delay();
                    element.playback.pause(frame_time(), delay);
                }

                Change::Paint
            },
        );

        context.bind_as(
            id,
            "reduced_motion",
            Prop::from_environment(|environment| environment.get::<ReducedMotionKey>()),
            |element: &mut RasterElement, reduced| {
                if element.reduced_motion == reduced {
                    return Change::None;
                }

                element.reduced_motion = reduced;
                if reduced {
                    element.playback.pause_for_reduced_motion();
                } else {
                    element.playback.resume();
                }

                Change::Paint
            },
        );

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<RasterNode>())
        else {
            return false;
        };

        let source_changed = self.source != old.source || self.limits != old.limits;
        let next_asset = source_changed.then(|| load_asset(&self.source, self.limits));
        let scale = self.scale;
        let resizable = self.resizable;
        let interpolation = self.interpolation;
        let content_mode = self.content_mode;
        let content_position = self.content_position;

        let updated = context
            .tree()
            .update_kind::<RasterElement>(id, |element| {
                let layout_changed = element.scale.to_bits() != scale.to_bits()
                    || element.resizable != resizable
                    || element.content_mode.is_some() != content_mode.is_some()
                    || next_asset.is_some();
                let paint_changed = element.interpolation != interpolation
                    || element.content_mode != content_mode
                    || element.content_position.x.to_bits() != content_position.x.to_bits()
                    || element.content_position.y.to_bits() != content_position.y.to_bits();

                element.scale = scale;
                element.resizable = resizable;
                element.interpolation = interpolation;
                element.content_mode = content_mode;
                element.content_position = content_position;
                if let Some(asset) = &next_asset {
                    element.asset = asset.clone();
                    element.playback.reset();
                }

                if layout_changed {
                    Change::Layout
                } else if paint_changed {
                    Change::Paint
                } else {
                    Change::None
                }
            })
            .is_some();

        if !updated {
            return false;
        }

        if let Some(asset) = next_asset
            && !context.rebind::<RasterElement, DecodedRef>(
                id,
                "decoded",
                Prop::from_fn(move || DecodedRef(asset.decoded.get())),
            )
        {
            return false;
        }

        if self.rendering_mode != old.rendering_mode
            && !context.rebind::<RasterElement, Option<Color>>(
                id,
                "tint",
                tint_prop(self.rendering_mode),
            )
        {
            return false;
        }

        if self.crop != old.crop
            && !context.rebind::<RasterElement, Option<Rect>>(id, "crop", crop_prop(&self.crop))
        {
            return false;
        }

        if self.playing != old.playing
            && !context.rebind::<RasterElement, bool>(id, "playing", self.playing.clone())
        {
            return false;
        }

        true
    }
}

/// A title with an icon in front of it.
pub struct Label {
    title: crate::environment::prop::Prop<String>,
    icon: Image,
}

impl Label {
    pub fn new(title: impl IntoProp<String>, icon: Image) -> Self {
        Self {
            title: title.into_prop(),
            icon,
        }
    }
}

impl IntoView for Label {
    fn into_view(self) -> View {
        HStack::new()
            .spacing(6.0)
            .child(self.icon)
            .child(Text::new(self.title))
            .into_view()
    }
}

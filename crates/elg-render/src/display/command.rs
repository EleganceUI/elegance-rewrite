//! What a frame draws: an immutable tree of drawing commands.
//!
//! A [`Scene`] is built on the UI thread and handed to the render thread, so everything in it is
//! `Send + Sync`: shared data sits behind `Arc`, and nothing refers to UI-thread objects.
//! Coordinates are points; the renderer scales them to pixels.

use elg_geometry::{CornerRadii, FillRule, Point, Polyline, Rect, Size};
use elg_paint::{BlendMode, Color, ColorMatrix, LayerTransform, Shadow, ShapeStyle};
use elg_text::{FieldKind, FontId};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A decoded raster image: straight-alpha sRGB RGBA, 8 bits per channel, rows top to bottom.
#[derive(Debug)]
pub struct Image {
    id: u64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(1);

impl Image {
    /// Wraps decoded pixels. Panics if `rgba` is not `width * height * 4` bytes.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Arc<Self> {
        let expected = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(4))
            .and_then(|bytes| usize::try_from(bytes).ok());
        assert_eq!(Some(rgba.len()), expected, "image data has the wrong size");
        Arc::new(Self {
            id: NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            rgba,
        })
    }

    /// A number that is unique to this image, for caching its GPU texture.
    pub fn id(&self) -> u64 {
        self.id
    }
}

impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// A source of video or GPU image frames that the render thread pulls from.
pub trait FrameSource: Send + Sync + std::fmt::Debug {
    /// A number no other source of this process has, for as long as the process runs: textures
    /// made for one source are never taken for another's. [`next_source_id`](crate::display::next_source_id)
    /// makes such numbers.
    fn id(&self) -> u64;

    /// A number that changes whenever a new frame is available.
    fn version(&self) -> u64;

    /// The newest frame, if the source has one in memory.
    fn frame(&self) -> Option<crate::display::VideoFrame> {
        None
    }

    /// Asks to be told when a new frame is available, by calling `wake` from any thread. The source
    /// keeps `wake` only as long as it is alive elsewhere, which is as long as whoever draws the
    /// source wants to be told. A source that does not call it is drawn again only when what shows
    /// it is.
    fn watch(&self, _wake: &std::sync::Arc<dyn Fn() + Send + Sync>) {}
}

/// How a video frame fits its rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentMode {
    /// The whole frame, on black.
    Fit,
    /// The frame fills the rectangle and is cropped.
    Fill,
}

/// One glyph of a run: its index in the font and where its origin goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedGlyph {
    /// The glyph index in the font.
    pub glyph: u32,
    /// Horizontal position of the glyph origin.
    pub x: f32,
    /// Vertical position of the glyph origin (the baseline).
    pub y: f32,
}

/// A rounded rectangle with a fill and an inside border.
#[derive(Debug, Clone, PartialEq)]
pub struct RectCommand {
    /// The rectangle.
    pub rect: Rect,
    /// The corner radii.
    pub radii: CornerRadii,
    /// What it is filled with.
    pub fill: ShapeStyle,
    /// The border colour.
    pub border: Color,
    /// The border width, drawn inside the edge.
    pub border_width: f32,
}

/// Glyphs of one font, size and colour.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphRun {
    pub font: FontId,
    /// The kind of distance field the glyphs are drawn from: by the role the font was used in.
    pub kind: FieldKind,
    /// The em size in points.
    pub size: f32,
    /// The text colour.
    pub color: Color,
    /// The glyphs, in drawing order.
    pub glyphs: Vec<PlacedGlyph>,
    /// A rectangle that contains every glyph's ink.
    pub bounds: Rect,
}

/// A blurred shadow under a rounded rectangle.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxShadowCommand {
    /// The rectangle, already moved and grown by the shadow's offset and spread.
    pub rect: Rect,
    /// The corner radii.
    pub radii: CornerRadii,
    /// The shadow colour.
    pub color: Color,
    /// The blur radius in points.
    pub radius: f32,
}

/// A blurred shadow inside a rounded rectangle.
#[derive(Debug, Clone, PartialEq)]
pub struct InnerShadowCommand {
    /// The rectangle.
    pub rect: Rect,
    /// The corner radii.
    pub radii: CornerRadii,
    /// The shadow colour.
    pub color: Color,
    /// The blur radius in points.
    pub radius: f32,
    /// How far the shadow's edge moves.
    pub offset: Point,
    /// How far the shadow's edge grows.
    pub spread: f32,
}

/// A filled vector shape. Its polygons are already flattened for the scale they are drawn at.
#[derive(Debug, Clone)]
pub struct PathCommand {
    /// The flattened outline, in the path's own coordinates.
    pub polygons: Arc<Vec<Polyline>>,
    /// A rectangle that contains the polygons.
    pub bounds: Rect,
    /// Scale from path coordinates to points.
    pub scale: f32,
    /// Where the path's origin goes.
    pub offset: Point,
    /// What it is filled with.
    pub fill: ShapeStyle,
    /// How overlaps are filled.
    pub rule: FillRule,
}

impl PartialEq for PathCommand {
    fn eq(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.polygons, &other.polygons) || self.polygons == other.polygons)
            && self.bounds == other.bounds
            && self.scale == other.scale
            && self.offset == other.offset
            && self.fill == other.fill
            && self.rule == other.rule
    }
}

/// How texels of a raster image are sampled when scaled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ImageInterpolation {
    /// Smooth bilinear/trilinear filtering with mipmaps.
    #[default]
    Linear,
    /// Nearest-neighbour sampling without smoothing (sharp pixels for pixel art, sprites, and QR codes).
    Nearest,
}

/// A raster image.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageCommand {
    /// Where it is drawn.
    pub rect: Rect,
    /// The part of the image drawn, as fractions; `(0, 0, 1, 1)` is all of it.
    pub uv: Rect,
    pub image: Arc<Image>,
    /// Opacity, 0 to 1.
    pub opacity: f32,
    /// How texels are sampled when scaled.
    pub interpolation: ImageInterpolation,
    /// Optional template tint colour: when `Some(color)`, the image's alpha channel masks `color`.
    pub tint: Option<Color>,
}

/// A frame of video or a GPU image.
#[derive(Debug, Clone)]
pub struct VideoCommand {
    /// Where it is drawn.
    pub rect: Rect,
    /// The part of the frame drawn, as fractions.
    pub uv: Rect,
    /// The source of frames.
    pub source: Arc<dyn FrameSource>,
    /// The source's version when the scene was built, so a new frame counts as a change.
    pub frame_version: u64,
    /// Opacity, 0 to 1.
    pub opacity: f32,
    /// Fit or fill, when the renderer should lay the frame out.
    pub content_mode: Option<ContentMode>,
}

impl PartialEq for VideoCommand {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source, &other.source)
            && self.frame_version == other.frame_version
            && self.rect == other.rect
            && self.uv == other.uv
            && self.opacity == other.opacity
            && self.content_mode == other.content_mode
    }
}

/// Content clipped to a rounded rectangle.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// The clip rectangle.
    pub rect: Rect,
    /// The clip's corner radii.
    pub radii: CornerRadii,
    /// What is drawn inside.
    pub children: Vec<Command>,
}

/// Scrolling content: clipped to the viewport and moved by the scroll offset.
#[derive(Debug, Clone, PartialEq)]
pub struct Scroll {
    /// Identifies the scroll view across frames, for its cached tiles.
    pub id: u64,
    /// Where the scroll view is.
    pub viewport: Rect,
    /// How far the content has scrolled; the children are in content coordinates.
    pub offset: Point,
    /// What is drawn.
    pub children: Vec<Command>,
}

/// Content drawn into its own image and then combined with what is behind it.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// A rectangle that contains the content.
    pub bounds: Rect,
    /// Opacity of the whole layer, 0 to 1.
    pub opacity: f32,
    /// A drop shadow of the layer's alpha.
    pub shadow: Option<Shadow>,
    /// An inner shadow of the layer's alpha.
    pub inner_shadow: Option<Shadow>,
    /// Blur radius in points, 0 for none.
    pub blur: f32,
    /// Whether the content fills its bounds, so the blur does not fade at the edges.
    pub blur_opaque: bool,
    /// A colour filter.
    pub color_matrix: Option<ColorMatrix>,
    /// How the layer combines with what is behind it.
    pub blend: BlendMode,
    /// A rotation and scale about a pivot, in the same coordinates as `bounds`.
    pub transform: Option<LayerTransform>,
    /// Content whose alpha limits what shows.
    pub mask: Option<Vec<Command>>,
    /// The content.
    pub children: Vec<Command>,
}

/// One drawing command.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// A rounded rectangle.
    Rect(RectCommand),
    /// A run of glyphs.
    Glyphs(GlyphRun),
    /// A shadow under a rounded rectangle.
    BoxShadow(BoxShadowCommand),
    /// A shadow inside a rounded rectangle.
    InnerShadow(InnerShadowCommand),
    /// A vector shape.
    Path(PathCommand),
    /// A raster image.
    Image(ImageCommand),
    /// A video or GPU image frame.
    Video(VideoCommand),
    /// Clipped content.
    Clip(Clip),
    /// Scrolling content.
    Scroll(Scroll),
    /// Content drawn into its own image.
    Layer(Box<Layer>),
}

/// Visits every command in `commands` in painter's order, recursing into container children and
/// layer masks.
pub fn visit_commands<'a>(commands: &'a [Command], visit: &mut impl FnMut(&'a Command)) {
    for command in commands {
        visit(command);

        match command {
            Command::Clip(clip) => visit_commands(&clip.children, visit),
            Command::Scroll(scroll) => visit_commands(&scroll.children, visit),
            Command::Layer(layer) => {
                visit_commands(&layer.children, visit);

                if let Some(mask) = &layer.mask {
                    visit_commands(mask, visit);
                }
            }
            Command::Rect(_)
            | Command::Glyphs(_)
            | Command::BoxShadow(_)
            | Command::InnerShadow(_)
            | Command::Path(_)
            | Command::Image(_)
            | Command::Video(_) => {}
        }
    }
}

/// Returns whether `predicate` holds for any command in `commands`, recursing into container
/// children and layer masks.
pub fn any_command(commands: &[Command], predicate: &mut impl FnMut(&Command) -> bool) -> bool {
    commands.iter().any(|command| {
        if predicate(command) {
            return true;
        }

        match command {
            Command::Clip(clip) => any_command(&clip.children, predicate),
            Command::Scroll(scroll) => any_command(&scroll.children, predicate),
            Command::Layer(layer) => {
                any_command(&layer.children, predicate)
                    || layer
                        .mask
                        .as_deref()
                        .is_some_and(|mask| any_command(mask, predicate))
            }
            Command::Rect(_)
            | Command::Glyphs(_)
            | Command::BoxShadow(_)
            | Command::InnerShadow(_)
            | Command::Path(_)
            | Command::Image(_)
            | Command::Video(_) => false,
        }
    })
}

/// Everything one frame draws.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// The window size in points.
    pub size: Size,
    /// Pixels per point.
    pub scale: f32,
    /// What the window is cleared to.
    pub background: Color,
    /// The commands, in painter's order.
    pub commands: Vec<Command>,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Scene>();
};

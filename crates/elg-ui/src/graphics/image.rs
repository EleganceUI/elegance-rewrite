//! Images: an icon of an icon set, which is a glyph of the font of the set, and the label that has
//! one.

use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::events::contains;
use crate::graphics::effects::EffectsExt;
use crate::graphics::icons::resolve;
use crate::graphics::paint::DisplayList;
use crate::graphics::raster::{ImageAsset, ImageLimits, ImageSource, load_asset};
use crate::graphics::svg::{Svg, SvgDocument};
use crate::layout::Layout;
use crate::stacks::{HStack, ZStack};
use crate::text::font::{Font, FontKey};
use crate::text::{Text, TextAlignment};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, View};
use crate::view::{LowerContext, ViewNode};
use elg_core::throw_usage;
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_render::display::{Command, ImageCommand};
use std::rc::Rc;
use std::sync::Arc;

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
    },
    Svg(Svg),
}

/// An image: an icon of an icon set, which is a glyph of the font of the set, or a picture from a
/// file or from encoded data.
///
/// An icon is named as `phosphor.heart`, or `heart` in the default set, with a variant at the end:
/// `heart.fill`. It takes the size and weight of the font around it, and the foreground colour,
/// and sits on the baseline of the text next to it.
///
/// A picture is PNG, JPEG, GIF (the first frame), BMP, TIFF, ICO or WebP, upright by its EXIF
/// orientation. It is as large as its pixels say, divided by `scale`, unless it is resizable. It is
/// read and its size known at once and decoded in the background; until then nothing is drawn.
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

    /// A vector image from inline SVG markup.
    pub fn svg(markup: impl Into<String>) -> Self {
        Self {
            kind: Kind::Svg(Svg::parse(markup)),
        }
    }

    /// A vector image from encoded UTF-8 SVG bytes.
    pub fn svg_data(data: impl Into<std::sync::Arc<[u8]>>) -> Self {
        Self {
            kind: Kind::Svg(Svg::data(data)),
        }
    }

    /// A vector image from an SVG file on disk.
    pub fn svg_file(path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            kind: Kind::Svg(Svg::file(path)),
        }
    }

    /// A vector image from a pre-parsed [`SvgDocument`].
    pub fn svg_document(document: std::sync::Arc<SvgDocument>) -> Self {
        Self {
            kind: Kind::Svg(Svg::document(document)),
        }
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
            Kind::Svg(svg) => {
                let updated = svg.clone().resizable();
                *svg = updated;
            }
            Kind::Icon { .. } => throw_usage(
                "resizable() applies to Images of files, data, and SVGs (icons size with .font())",
            ),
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
            environment.foreground_style()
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
            } => View::new(RasterNode {
                source,
                scale,
                limits,
                resizable,
            }),
            Kind::Svg(svg) => svg.into_view(),
        }
    }
}

/// The element of a picture.
struct RasterElement {
    asset: Rc<ImageAsset>,
    scale: f32,
    resizable: bool,
    pixels: Option<Arc<elg_render::display::Image>>,
}

impl ElementKind for RasterElement {
    fn name(&self) -> &'static str {
        "Image"
    }

    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        info.role = crate::accessibility::AccessRole::Image;
    }

    /// Its own size, where a picture that was not read is none; a resizable one takes what is
    /// proposed.
    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        let natural = if self.asset.failed {
            Size::default()
        } else {
            Size::new(
                self.asset.info.width as f32 / self.scale,
                self.asset.info.height as f32 / self.scale,
            )
        };

        if self.resizable {
            proposal.replacing_unspecified(natural)
        } else {
            natural
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let Some(image) = &self.pixels else {
            return;
        };

        list.commands.push(Command::Image(ImageCommand {
            rect: layout.frame_of(id),
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            image: image.clone(),
            opacity: 1.0,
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
struct PixelsRef(Option<Arc<elg_render::display::Image>>);

impl PartialEq for PixelsRef {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

struct RasterNode {
    source: ImageSource,
    scale: f32,
    limits: ImageLimits,
    resizable: bool,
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
            pixels: None,
        });

        // The pixels arrive when they are decoded: the picture is drawn, and is shown then.
        context.bind_as(
            id,
            "pixels",
            Prop::from_fn(move || PixelsRef(asset.pixels.get())),
            |element: &mut RasterElement, pixels| {
                element.pixels = pixels.0;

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

        let updated = context
            .tree()
            .update_kind::<RasterElement>(id, |element| {
                let layout_changed = element.scale.to_bits() != scale.to_bits()
                    || element.resizable != resizable
                    || next_asset.is_some();

                element.scale = scale;
                element.resizable = resizable;
                if let Some(asset) = &next_asset {
                    element.asset = asset.clone();
                }

                if layout_changed {
                    Change::Layout
                } else {
                    Change::None
                }
            })
            .is_some();

        if !updated {
            return false;
        }

        if let Some(asset) = next_asset {
            return context.rebind::<RasterElement, PixelsRef>(
                id,
                "pixels",
                Prop::from_fn(move || PixelsRef(asset.pixels.get())),
            );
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

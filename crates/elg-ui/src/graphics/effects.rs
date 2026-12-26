//! Effects: how a view's content is hit, clipped and moved, without changing its layout.

use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::graphics::paint::{CompositeEffect, DisplayList, paint_composited};
use crate::graphics::shapes::{AreaCache, IntoShape, MaskCache, Shape, ShapeKind, shape_outline};
use crate::layout::Layout;
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::{Animated, Animation, Interpolate};
use elg_geometry::{CornerRadii, Point, ProposedSize, Rect, Size, Transform2D};
use elg_paint::{BlendMode, Color, ColorMatrix, Shadow, UnitPoint};
use elg_render::display::{Clip, Command, Layer};

/// Whether the window is drawn with fewer effects, as on a CPU adapter: backdrop blurs are a flat tint,
/// views are not blurred, and only the shadows of single shapes are drawn. A view can read it to choose
/// another design, such as an opaque background where it would blur what is behind it.
pub struct FewerEffectsKey;

impl EnvironmentKey for FewerEffectsKey {
    type Value = bool;

    const NAME: &'static str = "elg.fewer_effects";

    fn default_value(_: &EnvironmentValues) -> bool {
        false
    }
}

/// Whether transformed views (`rotation_effect`, `scale_effect`, `skew_effect`,
/// `transform_effect`) invert their layer transform during hit testing and pointer delivery.
/// False by default so existing layout-space hit semantics remain unchanged.
pub struct HitTestTransformedKey;

impl EnvironmentKey for HitTestTransformedKey {
    type Value = bool;

    const NAME: &'static str = "elg.hit_test_transformed";

    fn default_value(_: &EnvironmentValues) -> bool {
        false
    }
}

/// What one effect modifier asks for. Each modifier is an element of its own, so chained ones
/// apply one after the other.
#[derive(Default)]
pub struct Effects {
    pub clip_shape: Option<Shape>,
    pub content_shape: Option<Shape>,
    /// False: the view and everything in it ignore the pointer.
    pub ignores_hits: bool,
    /// Moves what is drawn, and where it is hit, right and down, without affecting layout.
    pub offset: Option<(Prop<f32>, Prop<f32>)>,
    pub z_index: Option<Prop<f32>>,
    pub opacity: Option<Prop<f32>>,
    pub shadow: Option<Prop<Shadow>>,
    pub inner_shadow: Option<Prop<Shadow>>,
    /// The radius in points, and whether the content fills its bounds, so that blurred edges stay sharp.
    pub blur: Option<(Prop<f32>, bool)>,
    pub color_filter: Option<ColorFilter>,
    pub blend_mode: Option<BlendMode>,
    pub compositing_group: bool,
    pub rotation: Option<Prop<f32>>,
    pub scale: Option<(Prop<f32>, Prop<f32>)>,
    pub skew: Option<(Prop<f32>, Prop<f32>)>,
    pub transform: Option<Prop<Transform2D>>,
    /// What rotation, scale, skew, and transform turn about.
    pub anchor: UnitPoint,
    /// Per-effect override for transform-aware hit testing; `None` inherits
    /// [`HitTestTransformedKey`].
    pub hit_test_transformed: Option<bool>,
}

/// A colour adjustment of what a view draws, on straight sRGB values as CSS filter functions are.
#[derive(Clone)]
pub enum ColorFilter {
    /// Adds the amount to each channel: -1 is black, 0 unchanged, 1 white.
    Brightness(Prop<f32>),
    /// 0 is flat gray, 1 unchanged, more is more contrast.
    Contrast(Prop<f32>),
    /// 0 is gray, 1 unchanged, more is more vivid.
    Saturation(Prop<f32>),
    /// 0 is unchanged, 1 fully gray.
    Grayscale(Prop<f32>),
    /// Turns each hue around the colour wheel, in degrees.
    HueRotation(Prop<f32>),
    /// 0 is unchanged, 1 fully sepia.
    Sepia(Prop<f32>),
    /// 0 is unchanged, 1 inverted.
    Invert(Prop<f32>),
    /// Multiplies every pixel, its alpha too, by the colour.
    Multiply(Prop<Color>),
    /// Brightness becomes opacity: white stays, black goes.
    LuminanceToAlpha,
}

/// Which adjustment, once the amounts are read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterKind {
    Brightness,
    Contrast,
    Saturation,
    Grayscale,
    HueRotation,
    Sepia,
    Invert,
    Multiply,
    LuminanceToAlpha,
}

impl FilterKind {
    fn matrix(self, amount: impl Number, color: Color) -> ColorMatrix {
        let amount = amount.to_f32();
        match self {
            Self::Brightness => ColorMatrix::brightness(amount),
            Self::Contrast => ColorMatrix::contrast(amount),
            Self::Saturation => ColorMatrix::saturation(amount),
            Self::Grayscale => ColorMatrix::grayscale(amount),
            Self::HueRotation => ColorMatrix::hue_rotation(amount),
            Self::Sepia => ColorMatrix::sepia(amount),
            Self::Invert => ColorMatrix::invert(amount),
            Self::Multiply => ColorMatrix::multiply(color),
            Self::LuminanceToAlpha => ColorMatrix::luminance_to_alpha(),
        }
    }
}

/// How a blur treats the edges of what it blurs.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BlurOptions {
    /// The content fills its bounds, so its edges stay sharp and do not fade out.
    pub opaque: bool,
}

#[crate::dot_helpers]
impl BlurOptions {
    pub fn opaque(mut self, opaque: bool) -> Self {
        self.opaque = opaque;

        self
    }
}

/// Where a rotation or a scale is about, in unit coordinates of the view's frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AnchorOptions {
    pub anchor: UnitPoint,
    /// Overrides [`HitTestTransformedKey`] for this transform when `Some`.
    pub hit_test_transformed: Option<bool>,
}

#[crate::dot_helpers]
impl AnchorOptions {
    pub fn anchor(mut self, anchor: impl Into<UnitPoint>) -> Self {
        self.anchor = anchor.into();

        self
    }

    /// Enables or disables transform-aware hit testing for this transform.
    pub fn hit_test_transformed(mut self, enabled: bool) -> Self {
        self.hit_test_transformed = Some(enabled);

        self
    }
}

struct EffectElement {
    clip_shape: Option<ShapeKind>,
    content_shape: Option<ShapeKind>,
    allows_hit_testing: bool,
    hit_test_transformed: bool,
    z_index: Option<f32>,
    shadow: Option<Animated<Shadow>>,
    inner_shadow: Option<Animated<Shadow>>,
    blur_opaque: bool,
    filter: Option<FilterKind>,
    blend: BlendMode,
    compositing_group: bool,
    anchor: UnitPoint,
    clip_area: AreaCache,
    clip_mask: MaskCache,
    content_area: AreaCache,
    /// What changes with time when it is bound to something that changes in an animation: the
    /// value that is drawn is read at the frame it is drawn at (see [`Shown`]).
    offset_x: Animated<f32>,
    offset_y: Animated<f32>,
    opacity: Animated<f32>,
    blur: Animated<f32>,
    filter_amount: Animated<f32>,
    filter_color: Animated<Color>,
    rotation: Animated<f32>,
    scale_x: Animated<f32>,
    scale_y: Animated<f32>,
    skew_x: Animated<f32>,
    skew_y: Animated<f32>,
    transform: Animated<Transform2D>,
}

/// The animated values of an effect, at the time of a frame.
#[derive(Clone, Copy)]
struct Shown {
    offset: Point,
    opacity: f32,
    blur: f32,
    shadow: Option<Shadow>,
    inner_shadow: Option<Shadow>,
    filter_amount: f32,
    filter_color: Color,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    skew_x: f32,
    skew_y: f32,
    transform: Transform2D,
}

impl EffectElement {
    fn shown(&self) -> Shown {
        Shown {
            offset: Point::new(self.offset_x.current(), self.offset_y.current()),
            opacity: self.opacity.current(),
            blur: self.blur.current(),
            shadow: self.shadow.as_ref().map(Animated::current),
            inner_shadow: self.inner_shadow.as_ref().map(Animated::current),
            filter_amount: self.filter_amount.current(),
            filter_color: self.filter_color.current(),
            rotation: self.rotation.current(),
            scale_x: self.scale_x.current(),
            scale_y: self.scale_y.current(),
            skew_x: self.skew_x.current(),
            skew_y: self.skew_y.current(),
            transform: self.transform.current(),
        }
    }

    /// Whether any of the values is still on its way to where it was set.
    fn animating(&self) -> bool {
        self.offset_x.animating()
            || self.offset_y.animating()
            || self.opacity.animating()
            || self.blur.animating()
            || self.shadow.as_ref().is_some_and(Animated::animating)
            || self.inner_shadow.as_ref().is_some_and(Animated::animating)
            || self.filter_amount.animating()
            || self.filter_color.animating()
            || self.rotation.animating()
            || self.scale_x.animating()
            || self.scale_y.animating()
            || self.skew_x.animating()
            || self.skew_y.animating()
            || self.transform.animating()
    }

    fn content(layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }

    fn color_matrix(&self, shown: &Shown) -> Option<ColorMatrix> {
        self.filter
            .map(|kind| kind.matrix(shown.filter_amount, shown.filter_color))
    }

    fn composite(&self, shown: &Shown) -> CompositeEffect {
        CompositeEffect {
            offset: shown.offset,
            opacity: shown.opacity,
            blur: shown.blur,
            blur_opaque: self.blur_opaque,
            rotation: shown.rotation,
            scale_x: shown.scale_x,
            scale_y: shown.scale_y,
            skew_x: shown.skew_x,
            skew_y: shown.skew_y,
            transform: shown.transform,
            anchor: self.anchor,
            shadow: shown.shadow,
            inner_shadow: shown.inner_shadow,
            color_matrix: self.color_matrix(shown),
            blend: self.blend,
            compositing_group: self.compositing_group,
        }
    }
}

impl ElementKind for EffectElement {
    fn name(&self) -> &'static str {
        "Effect"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let shown = self.shown();

        if let Some(clip) = &self.clip_shape {
            out.badges.clip = true;
            out.property("clip", "yes");
            if let ShapeKind::RoundedRectangle(radii) = clip {
                out.metrics.corner_radii = Some(*radii);
            }
        }

        if shown.opacity != 1.0 || *self.opacity.target() != 1.0 {
            out.metrics.opacity = Some(shown.opacity);
            out.property("opacity", shown.opacity);
        }

        if let Some(shadow) = &shown.shadow {
            out.property(
                "shadow",
                format!("r {:.1} ({:.1}, {:.1})", shadow.radius, shadow.x, shadow.y),
            );
            out.swatch("shadow color", shadow.color);
        }

        if let Some(inner) = &shown.inner_shadow {
            out.property(
                "inner shadow",
                format!("r {:.1} ({:.1}, {:.1})", inner.radius, inner.x, inner.y),
            );
            out.swatch("inner shadow color", inner.color);
        }

        if shown.offset != Point::default()
            || *self.offset_x.target() != 0.0
            || *self.offset_y.target() != 0.0
        {
            out.metrics.offset = Some(shown.offset);
            out.property(
                "offset",
                format!("{:.1}, {:.1}", shown.offset.x, shown.offset.y),
            );
        }

        if shown.scale_x != 1.0
            || shown.scale_y != 1.0
            || *self.scale_x.target() != 1.0
            || *self.scale_y.target() != 1.0
        {
            out.metrics.scale = Some((shown.scale_x, shown.scale_y));
            out.property(
                "scale",
                format!("{:.2} × {:.2}", shown.scale_x, shown.scale_y),
            );
        }

        if let Some(z_index) = self.z_index {
            out.property("z", z_index);
        }

        if shown.blur > 0.0 || *self.blur.target() > 0.0 {
            out.property("blur", shown.blur);
        }

        if shown.rotation != 0.0 || *self.rotation.target() != 0.0 {
            out.metrics.rotation_deg = Some(shown.rotation);
            out.property("rotation", format!("{:.1}°", shown.rotation));
        }

        if shown.skew_x != 0.0
            || shown.skew_y != 0.0
            || *self.skew_x.target() != 0.0
            || *self.skew_y.target() != 0.0
        {
            out.property(
                "skew",
                format!("{:.1}°, {:.1}°", shown.skew_x, shown.skew_y),
            );
        }

        if !shown.transform.is_identity() || !self.transform.target().is_identity() {
            let t = shown.transform;

            out.property(
                "transform",
                format!(
                    "[{:.2}, {:.2}, {:.2}, {:.2}, {:.1}, {:.1}]",
                    t.a, t.b, t.c, t.d, t.tx, t.ty
                ),
            );
        }

        if self.blend != BlendMode::default() {
            out.property("blend", format!("{:?}", self.blend));
        }

        if self.animating() {
            out.badges.animating = true;
        }

        // What needs a layer of its own to be drawn: it costs a pass of the renderer.
        if *self.blur.target() > 0.0
            || self.filter.is_some()
            || self.blend != BlendMode::default()
            || self.compositing_group
        {
            out.badges.layer = true;
            out.property("cost", "offscreen layer");
        }
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        Self::content(layout, id).map_or(Size::default(), |content| {
            layout.size_that_fits(content, proposal)
        })
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        if let Some(content) = Self::content(layout, id) {
            layout.place(content, Point::new(bounds.x, bounds.y), proposal);
        }
    }

    fn wrapped_child(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        Self::content(layout, id)
    }

    fn z_index(&mut self, layout: &mut Layout<'_>, id: ElementId) -> f32 {
        match self.z_index {
            Some(z) => z,
            None => Self::content(layout, id).map_or(0.0, |content| layout.z_index(content)),
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let Some(content) = Self::content(layout, id) else {
            return;
        };

        let frame = layout.frame_of(id);
        let mut inner = list.scratch();

        // Clipped to a shape: analytically to a rounded rectangle, and through a mask for a path.
        match &self.clip_shape {
            None => layout.paint(content, &mut inner),
            Some(shape) => {
                let mut clipped = list.scratch();

                layout.paint(content, &mut clipped);

                inner.absorb(&clipped);

                match self.clip_mask.mask(shape, frame, list.scale) {
                    Some(mask) => {
                        let bounds = Rect::new(
                            frame.x + mask.bounds.x,
                            frame.y + mask.bounds.y,
                            mask.bounds.width,
                            mask.bounds.height,
                        );

                        inner.hold_rings_of(&mut clipped, bounds, Point::default());
                        inner.commands.push(Command::Layer(Box::new(Layer {
                            bounds,
                            opacity: 1.0,
                            shadow: None,
                            inner_shadow: None,
                            blur: 0.0,
                            blur_opaque: false,
                            color_matrix: None,
                            blend: BlendMode::Normal,
                            transform: None,
                            mask: Some(vec![Command::Path(mask)]),
                            children: vec![Command::Clip(Clip {
                                rect: bounds,
                                radii: CornerRadii::default(),
                                children: clipped.commands,
                            })],
                        })));
                    }
                    // A path with nothing in it clips everything away, as hit testing says, and the rings with it.
                    None if matches!(shape, ShapeKind::Path(_)) => {}
                    None => {
                        let (rect, radii) = shape_outline(shape, frame);

                        inner.hold_rings_of(&mut clipped, rect, Point::default());
                        inner.commands.push(Command::Clip(Clip {
                            rect,
                            radii,
                            children: clipped.commands,
                        }));
                    }
                }
            }
        }

        let shown = self.shown();

        paint_composited(&self.composite(&shown), inner, frame, list);

        list.animating |= self.animating();
    }

    fn content_offset(&self) -> Point {
        self.shown().offset
    }

    fn map_hit_point(&self, frame: Rect, point: Point) -> Option<Point> {
        let shown = self.shown();

        if self.hit_test_transformed {
            self.composite(&shown).inverse_hit_point(frame, point)
        } else {
            Some(Point::new(
                point.x - shown.offset.x,
                point.y - shown.offset.y,
            ))
        }
    }

    fn allows_hit_testing(&self) -> bool {
        self.allows_hit_testing
    }

    fn clips_hit_testing(&self) -> bool {
        self.clip_shape.is_some() || self.content_shape.is_some()
    }

    fn clips_drawing(&self) -> bool {
        self.clip_shape.is_some()
    }

    fn covers_hit_frame(&self) -> bool {
        self.content_shape.is_some()
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        if !self.allows_hit_testing {
            return false;
        }

        // The content is drawn offset (and optionally transformed), so the pointer is mapped back
        // into layout coordinates before testing shapes and descendants.
        let frame = layout.frame_of(id);
        let Some(point) = self.map_hit_point(frame, point) else {
            return false;
        };
        let content = Self::content(layout, id);

        if let Some(shape) = &self.content_shape {
            if !shape.contains(point, frame, &mut self.content_area) {
                return false;
            }

            // What is under the pointer is noted, if there is something; the shape takes the hit
            // either way.
            if let Some(content) = content {
                layout.hit_test(content, point, path);
            }

            return true;
        }

        if let Some(shape) = &self.clip_shape
            && !shape.contains(point, frame, &mut self.clip_area)
        {
            return false;
        }

        content.is_some_and(|content| layout.hit_test(content, point, path))
    }
}

struct Effected {
    content: View,
    effects: Effects,
}

impl Effects {
    fn has_transform(&self) -> bool {
        self.rotation.is_some()
            || self.scale.is_some()
            || self.skew.is_some()
            || self.transform.is_some()
    }

    fn hit_test_transformed_prop(&self) -> Prop<bool> {
        match self.hit_test_transformed {
            Some(enabled) => Prop::Value(enabled),
            None => Prop::from_environment(|environment: &EnvironmentValues| {
                environment.get::<HitTestTransformedKey>()
            }),
        }
    }

    /// Whether `self` and `other` bind the exact same set of animated/reactive properties so
    /// an existing `EffectElement` can be updated in place.
    fn same_binding_shape(&self, other: &Effects) -> bool {
        self.blur.is_some() == other.blur.is_some()
            && self.shadow.is_some() == other.shadow.is_some()
            && self.inner_shadow.is_some() == other.inner_shadow.is_some()
            && self.color_filter.as_ref().map(ColorFilter::kind)
                == other.color_filter.as_ref().map(ColorFilter::kind)
            && self.rotation.is_some() == other.rotation.is_some()
            && self.scale.is_some() == other.scale.is_some()
            && self.skew.is_some() == other.skew.is_some()
            && self.transform.is_some() == other.transform.is_some()
            && self.offset.is_some() == other.offset.is_some()
            && self.z_index.is_some() == other.z_index.is_some()
            && self.opacity.is_some() == other.opacity.is_some()
    }
}

impl ViewNode for Effected {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let effects = &self.effects;
        let id = context.tree().insert(EffectElement {
            clip_shape: effects.clip_shape.as_ref().map(|s| s.kind().clone()),
            content_shape: effects.content_shape.as_ref().map(|s| s.kind().clone()),
            allows_hit_testing: !effects.ignores_hits,
            hit_test_transformed: effects.hit_test_transformed.unwrap_or(false),
            z_index: None,
            shadow: effects.shadow.as_ref().map(|_| Animated::new(Shadow::NONE)),
            inner_shadow: effects
                .inner_shadow
                .as_ref()
                .map(|_| Animated::new(Shadow::NONE)),
            blur_opaque: effects.blur.as_ref().is_some_and(|(_, opaque)| *opaque),
            filter: effects.color_filter.as_ref().map(ColorFilter::kind),
            blend: effects.blend_mode.unwrap_or_default(),
            compositing_group: effects.compositing_group,
            anchor: effects.anchor,
            clip_area: AreaCache::default(),
            clip_mask: MaskCache::default(),
            content_area: AreaCache::default(),
            offset_x: Animated::new(0.0),
            offset_y: Animated::new(0.0),
            opacity: Animated::new(1.0),
            blur: Animated::new(0.0),
            filter_amount: Animated::new(
                effects
                    .color_filter
                    .as_ref()
                    .map_or(1.0, |filter| filter.kind().neutral()),
            ),
            filter_color: Animated::new(Color::WHITE),
            rotation: Animated::new(0.0),
            scale_x: Animated::new(1.0),
            scale_y: Animated::new(1.0),
            skew_x: Animated::new(0.0),
            skew_y: Animated::new(0.0),
            transform: Animated::new(Transform2D::IDENTITY),
        });

        if let Some(shadow) = &effects.shadow {
            context.bind_animated_as(
                id,
                "shadow",
                shadow.clone(),
                |effect: &mut EffectElement, shadow, animation| {
                    let shadow = sanitize_shadow(shadow);

                    effect
                        .shadow
                        .as_mut()
                        .map_or(Change::None, |slot| glide(slot, shadow, animation))
                },
            );
        }

        if let Some(inner_shadow) = &effects.inner_shadow {
            context.bind_animated_as(
                id,
                "inner_shadow",
                inner_shadow.clone(),
                |effect: &mut EffectElement, shadow, animation| {
                    let shadow = sanitize_shadow(shadow);

                    effect
                        .inner_shadow
                        .as_mut()
                        .map_or(Change::None, |slot| glide(slot, shadow, animation))
                },
            );
        }

        if effects.has_transform() {
            context.bind_as(
                id,
                "hit_test_transformed",
                effects.hit_test_transformed_prop(),
                |effect: &mut EffectElement, enabled| {
                    effect.hit_test_transformed = enabled;

                    Change::None
                },
            );
        }

        if let Some((radius, _)) = &effects.blur {
            context.bind_animated_as(
                id,
                "blur",
                radius.clone(),
                |effect: &mut EffectElement, radius, animation| {
                    let radius = finite_or(radius, 0.0);

                    glide(&mut effect.blur, radius, animation)
                },
            );
        }

        if let Some(filter) = &effects.color_filter {
            let kind = filter.kind();

            if let Some(amount) = filter.amount() {
                context.bind_animated_as(
                    id,
                    "filter_amount",
                    amount,
                    move |effect: &mut EffectElement, amount, animation| {
                        let amount = finite_or(amount, kind.neutral());

                        glide(&mut effect.filter_amount, amount, animation)
                    },
                );
            }

            if let ColorFilter::Multiply(color) = filter {
                context.bind_animated_as(
                    id,
                    "filter_color",
                    color.clone(),
                    |effect: &mut EffectElement, color, animation| {
                        let finite = [color.r, color.g, color.b, color.a]
                            .iter()
                            .all(|channel| channel.is_finite());
                        let color = if finite { color } else { Color::WHITE };

                        glide(&mut effect.filter_color, color, animation)
                    },
                );
            }
        }

        if let Some(degrees) = &effects.rotation {
            context.bind_animated_as(
                id,
                "rotation",
                degrees.clone(),
                |effect: &mut EffectElement, degrees, animation| {
                    glide(&mut effect.rotation, finite_or(degrees, 0.0), animation)
                },
            );
        }

        if let Some((x, y)) = &effects.scale {
            context.bind_animated_as(
                id,
                "scale_x",
                x.clone(),
                |effect: &mut EffectElement, x, animation| {
                    glide(&mut effect.scale_x, finite_or(x, 1.0), animation)
                },
            );
            context.bind_animated_as(
                id,
                "scale_y",
                y.clone(),
                |effect: &mut EffectElement, y, animation| {
                    glide(&mut effect.scale_y, finite_or(y, 1.0), animation)
                },
            );
        }

        if let Some((x, y)) = &effects.skew {
            context.bind_animated_as(
                id,
                "skew_x",
                x.clone(),
                |effect: &mut EffectElement, x, animation| {
                    glide(&mut effect.skew_x, finite_or(x, 0.0), animation)
                },
            );
            context.bind_animated_as(
                id,
                "skew_y",
                y.clone(),
                |effect: &mut EffectElement, y, animation| {
                    glide(&mut effect.skew_y, finite_or(y, 0.0), animation)
                },
            );
        }

        if let Some(transform) = &effects.transform {
            context.bind_animated_as(
                id,
                "transform",
                transform.clone(),
                |effect: &mut EffectElement, transform, animation| {
                    let transform = if transform.is_finite() {
                        transform
                    } else {
                        Transform2D::IDENTITY
                    };

                    glide(&mut effect.transform, transform, animation)
                },
            );
        }

        if let Some((x, y)) = &effects.offset {
            context.bind_animated_as(
                id,
                "offset_x",
                x.clone(),
                |effect: &mut EffectElement, x, animation| {
                    glide(&mut effect.offset_x, finite_or(x, 0.0), animation)
                },
            );
            context.bind_animated_as(
                id,
                "offset_y",
                y.clone(),
                |effect: &mut EffectElement, y, animation| {
                    glide(&mut effect.offset_y, finite_or(y, 0.0), animation)
                },
            );
        }

        if let Some(z) = &effects.z_index {
            context.bind_as(id, "z_index", z.clone(), |effect: &mut EffectElement, z| {
                let z = finite_or(z, 0.0);
                let same = effect.z_index == Some(z);

                effect.z_index = Some(z);

                if same { Change::None } else { Change::Paint }
            });
        }

        if let Some(opacity) = &effects.opacity {
            context.bind_animated_as(
                id,
                "opacity",
                opacity.clone(),
                |effect: &mut EffectElement, opacity, animation| {
                    glide(
                        &mut effect.opacity,
                        finite_or(opacity, 1.0).clamp(0.0, 1.0),
                        animation,
                    )
                },
            );
        }

        crate::view::update::watch_owned_children(context, id);

        let content = self.content.lower_owned(context);

        context.tree().attach(id, content);

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Effected>()) else {
            return false;
        };

        if !self.effects.same_binding_shape(&old.effects) {
            return false;
        }

        let effects = &self.effects;
        let clip_shape = effects.clip_shape.as_ref().map(|s| s.kind().clone());
        let content_shape = effects.content_shape.as_ref().map(|s| s.kind().clone());
        let allows_hit_testing = !effects.ignores_hits;
        let blur_opaque = effects.blur.as_ref().is_some_and(|(_, opaque)| *opaque);
        let blend = effects.blend_mode.unwrap_or_default();
        let compositing_group = effects.compositing_group;
        let anchor = effects.anchor;

        let updated = context
            .tree()
            .update_kind::<EffectElement>(id, |element| {
                let mut paint = false;

                if element.clip_shape != clip_shape {
                    element.clip_shape = clip_shape;
                    element.clip_area = AreaCache::default();
                    element.clip_mask = MaskCache::default();
                    paint = true;
                }
                if element.content_shape != content_shape {
                    element.content_shape = content_shape;
                    element.content_area = AreaCache::default();
                }
                element.allows_hit_testing = allows_hit_testing;
                if element.blur_opaque != blur_opaque {
                    element.blur_opaque = blur_opaque;
                    paint = true;
                }
                if element.blend != blend {
                    element.blend = blend;
                    paint = true;
                }
                if element.compositing_group != compositing_group {
                    element.compositing_group = compositing_group;
                    paint = true;
                }
                if element.anchor != anchor {
                    element.anchor = anchor;
                    paint = true;
                }

                if paint { Change::Paint } else { Change::None }
            })
            .is_some();

        if !updated {
            return false;
        }

        let mut ok = true;

        if let Some(shadow) = &effects.shadow {
            ok &= context.rebind::<EffectElement, Shadow>(id, "shadow", shadow.clone());
        }
        if let Some(inner_shadow) = &effects.inner_shadow {
            ok &= context.rebind::<EffectElement, Shadow>(id, "inner_shadow", inner_shadow.clone());
        }
        if effects.has_transform() {
            ok &= context.rebind::<EffectElement, bool>(
                id,
                "hit_test_transformed",
                effects.hit_test_transformed_prop(),
            );
        }

        if let Some((radius, _)) = &effects.blur {
            ok &= context.rebind::<EffectElement, f32>(id, "blur", radius.clone());
        }
        if let Some(filter) = &effects.color_filter {
            if let Some(amount) = filter.amount() {
                ok &= context.rebind::<EffectElement, f32>(id, "filter_amount", amount);
            }
            if let ColorFilter::Multiply(color) = filter {
                ok &= context.rebind::<EffectElement, Color>(id, "filter_color", color.clone());
            }
        }
        if let Some(degrees) = &effects.rotation {
            ok &= context.rebind::<EffectElement, f32>(id, "rotation", degrees.clone());
        }
        if let Some((x, y)) = &effects.scale {
            ok &= context.rebind::<EffectElement, f32>(id, "scale_x", x.clone());
            ok &= context.rebind::<EffectElement, f32>(id, "scale_y", y.clone());
        }
        if let Some((x, y)) = &effects.skew {
            ok &= context.rebind::<EffectElement, f32>(id, "skew_x", x.clone());
            ok &= context.rebind::<EffectElement, f32>(id, "skew_y", y.clone());
        }
        if let Some(transform) = &effects.transform {
            ok &= context.rebind::<EffectElement, Transform2D>(id, "transform", transform.clone());
        }
        if let Some((x, y)) = &effects.offset {
            ok &= context.rebind::<EffectElement, f32>(id, "offset_x", x.clone());
            ok &= context.rebind::<EffectElement, f32>(id, "offset_y", y.clone());
        }
        if let Some(z) = &effects.z_index {
            ok &= context.rebind::<EffectElement, f32>(id, "z_index", z.clone());
        }
        if let Some(opacity) = &effects.opacity {
            ok &= context.rebind::<EffectElement, f32>(id, "opacity", opacity.clone());
        }

        ok && crate::view::update::update_only_child(&self.content, &old.content, id, context)
    }
}

/// `value` when it is a number, and `fallback` for what is not.
fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn sanitize_shadow(shadow: Shadow) -> Shadow {
    let color = if [
        shadow.color.r,
        shadow.color.g,
        shadow.color.b,
        shadow.color.a,
    ]
    .iter()
    .all(|c| c.is_finite())
    {
        shadow.color
    } else {
        Color::CLEAR
    };

    Shadow {
        color,
        radius: finite_or(shadow.radius, 0.0).max(0.0),
        x: finite_or(shadow.x, 0.0),
        y: finite_or(shadow.y, 0.0),
        spread: finite_or(shadow.spread, 0.0),
    }
}

/// Moves an animated value to `value`, with `animation` if there is one, and says what that asks
/// for: a frame, when it is a different value than it is moving to.
pub(crate) fn glide<T: PartialEq + Interpolate>(
    slot: &mut Animated<T>,
    value: T,
    animation: Option<&Animation>,
) -> Change {
    if *slot.target() == value {
        return Change::None;
    }

    slot.set(value, animation);

    Change::Paint
}

impl ColorFilter {
    fn kind(&self) -> FilterKind {
        match self {
            Self::Brightness(_) => FilterKind::Brightness,
            Self::Contrast(_) => FilterKind::Contrast,
            Self::Saturation(_) => FilterKind::Saturation,
            Self::Grayscale(_) => FilterKind::Grayscale,
            Self::HueRotation(_) => FilterKind::HueRotation,
            Self::Sepia(_) => FilterKind::Sepia,
            Self::Invert(_) => FilterKind::Invert,
            Self::Multiply(_) => FilterKind::Multiply,
            Self::LuminanceToAlpha => FilterKind::LuminanceToAlpha,
        }
    }

    /// The prop of the amount, for the filters that have one.
    fn amount(&self) -> Option<Prop<f32>> {
        match self {
            Self::Brightness(amount)
            | Self::Contrast(amount)
            | Self::Saturation(amount)
            | Self::Grayscale(amount)
            | Self::HueRotation(amount)
            | Self::Sepia(amount)
            | Self::Invert(amount) => Some(amount.clone()),
            Self::Multiply(_) | Self::LuminanceToAlpha => None,
        }
    }
}

impl FilterKind {
    /// The amount that changes nothing, and what stands for a number that is not one.
    fn neutral(self) -> f32 {
        match self {
            Self::Contrast | Self::Saturation => 1.0,
            _ => 0.0,
        }
    }
}

pub(crate) fn effected(content: impl IntoView, effects: Effects) -> View {
    View::new(Effected {
        content: content.into_view(),
        effects,
    })
}

/// A shadow that is made by naming what is not the default.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShadowOptions {
    pub shadow: Shadow,
}

#[crate::dot_helpers]
impl ShadowOptions {
    pub fn color(mut self, color: impl Into<Color>) -> Self {
        self.shadow.color = color.into();

        self
    }

    /// The blur radius, in points.
    pub fn radius(mut self, radius: impl Number) -> Self {
        self.shadow.radius = radius.to_f32();

        self
    }

    pub fn x(mut self, x: impl Number) -> Self {
        self.shadow.x = x.to_f32();

        self
    }

    pub fn y(mut self, y: impl Number) -> Self {
        self.shadow.y = y.to_f32();

        self
    }

    /// How far it grows beyond the shape, in points.
    pub fn spread(mut self, spread: impl Number) -> Self {
        self.shadow.spread = spread.to_f32();

        self
    }
}

/// The modifiers that change how a view is hit and moved.
#[crate::dot_helpers]
pub trait EffectsExt: IntoView + Sized {
    /// Draws and takes hits only inside `shape`, which fills the view's bounds.
    fn clip_shape(self, shape: impl IntoShape) -> View {
        effected(
            self,
            Effects {
                clip_shape: Some(shape.into_shape()),
                ..Effects::default()
            },
        )
    }

    /// Clips to the bounds.
    fn clipped(self) -> View {
        self.clip_shape(crate::graphics::shapes::Rectangle)
    }

    /// Clips to a rounded rectangle.
    fn corner_radius(self, radius: impl Number) -> View {
        let radius = radius.to_f32();
        self.clip_shape(Shape::rounded_rectangle(radius))
    }

    /// Takes hits where `shape`, which fills the view's bounds, is instead of where the content
    /// draws.
    fn content_shape(self, shape: impl IntoShape) -> View {
        effected(
            self,
            Effects {
                content_shape: Some(shape.into_shape()),
                ..Effects::default()
            },
        )
    }

    /// With false, the view and everything in it ignore the pointer.
    fn allows_hit_testing(self, allows: bool) -> View {
        effected(
            self,
            Effects {
                ignores_hits: !allows,
                ..Effects::default()
            },
        )
    }

    /// Moves what is drawn, and where it is hit, without moving the layout.
    fn offset(self, x: impl IntoProp<f32>, y: impl IntoProp<f32>) -> View {
        effected(
            self,
            Effects {
                offset: Some((x.into_prop(), y.into_prop())),
                ..Effects::default()
            },
        )
    }

    /// Fades the view and what it draws, 0 to 1.
    fn opacity(self, opacity: impl IntoProp<f32>) -> View {
        effected(
            self,
            Effects {
                opacity: Some(opacity.into_prop()),
                ..Effects::default()
            },
        )
    }

    /// A shadow as `options` say, from the default one: `.shadow(radius: 4, y: 2)`.
    fn shadow_with(self, options: impl FnOnce(ShadowOptions) -> ShadowOptions) -> View {
        self.shadow(options(ShadowOptions::default()).shadow)
    }

    /// An inner shadow as `options` say, from the default one.
    fn inner_shadow_with(self, options: impl FnOnce(ShadowOptions) -> ShadowOptions) -> View {
        self.inner_shadow(options(ShadowOptions::default()).shadow)
    }

    /// A shadow of the shape of what the view draws. Accepts a static [`Shadow`], a theme
    /// [`ShadowToken`](crate::ShadowToken), or any reactive prop, and glides smoothly when
    /// animated.
    fn shadow(self, shadow: impl IntoProp<Shadow>) -> View {
        effected(
            self,
            Effects {
                shadow: Some(shadow.into_prop()),
                ..Effects::default()
            },
        )
    }

    /// A shadow inside the shape of what the view draws, from its edges inward. Accepts a static
    /// [`Shadow`], a theme [`ShadowToken`](crate::ShadowToken), or any reactive prop, and glides
    /// smoothly when animated.
    fn inner_shadow(self, shadow: impl IntoProp<Shadow>) -> View {
        effected(
            self,
            Effects {
                inner_shadow: Some(shadow.into_prop()),
                ..Effects::default()
            },
        )
    }

    /// Blurs what the view draws with a Gaussian of `radius` points.
    fn blur(self, radius: impl IntoProp<f32>) -> View {
        self.blur_with(radius, |options| options)
    }

    /// The same, with options on how the edges are blurred.
    fn blur_with(
        self,
        radius: impl IntoProp<f32>,
        options: impl FnOnce(BlurOptions) -> BlurOptions,
    ) -> View {
        effected(
            self,
            Effects {
                blur: Some((radius.into_prop(), options(BlurOptions::default()).opaque)),
                ..Effects::default()
            },
        )
    }

    /// Adjusts the colours of what the view draws.
    fn color_filter(self, filter: ColorFilter) -> View {
        effected(
            self,
            Effects {
                color_filter: Some(filter),
                ..Effects::default()
            },
        )
    }

    /// Adds `amount` to each colour: -1 is black, 0 unchanged, 1 white.
    fn brightness(self, amount: impl IntoProp<f32>) -> View {
        self.color_filter(ColorFilter::Brightness(amount.into_prop()))
    }

    /// 0 is flat gray, 1 unchanged, more is more contrast.
    fn contrast(self, amount: impl IntoProp<f32>) -> View {
        self.color_filter(ColorFilter::Contrast(amount.into_prop()))
    }

    /// 0 is gray, 1 unchanged, more is more vivid.
    fn saturation(self, amount: impl IntoProp<f32>) -> View {
        self.color_filter(ColorFilter::Saturation(amount.into_prop()))
    }

    /// 0 is unchanged, 1 fully gray.
    fn grayscale(self, amount: impl IntoProp<f32>) -> View {
        self.color_filter(ColorFilter::Grayscale(amount.into_prop()))
    }

    /// Turns each hue around the colour wheel by `degrees`.
    fn hue_rotation(self, degrees: impl IntoProp<f32>) -> View {
        self.color_filter(ColorFilter::HueRotation(degrees.into_prop()))
    }

    /// 0 is unchanged, 1 fully sepia.
    fn sepia(self, amount: impl IntoProp<f32>) -> View {
        self.color_filter(ColorFilter::Sepia(amount.into_prop()))
    }

    /// Inverts the colours.
    fn color_invert(self) -> View {
        self.color_invert_amount(1.0)
    }

    /// Inverts the colours by `amount`: 0 is unchanged, 1 inverted.
    fn color_invert_amount(self, amount: impl IntoProp<f32>) -> View {
        self.color_filter(ColorFilter::Invert(amount.into_prop()))
    }

    /// Multiplies every pixel, its alpha too, by `color`: tints what is white and darkens the
    /// rest.
    fn color_multiply(self, color: impl IntoProp<Color>) -> View {
        self.color_filter(ColorFilter::Multiply(color.into_prop()))
    }

    /// Makes brightness opacity: white stays and black goes.
    fn luminance_to_alpha(self) -> View {
        self.color_filter(ColorFilter::LuminanceToAlpha)
    }

    /// How what the view draws combines with what is behind it.
    fn blend_mode(self, mode: impl Into<BlendMode>) -> View {
        effected(
            self,
            Effects {
                blend_mode: Some(mode.into()),
                ..Effects::default()
            },
        )
    }

    /// Draws what is inside as one image first, and combines that: blend modes inside blend with
    /// each other only.
    fn compositing_group(self) -> View {
        effected(
            self,
            Effects {
                compositing_group: true,
                ..Effects::default()
            },
        )
    }

    /// Turns what the view draws by `degrees` clockwise about its centre, without changing its
    /// layout or where it is hit.
    fn rotation_effect(self, degrees: impl IntoProp<f32>) -> View {
        self.rotation_effect_with(degrees, |options| options)
    }

    /// The same, about the point `options` say.
    fn rotation_effect_with(
        self,
        degrees: impl IntoProp<f32>,
        options: impl FnOnce(AnchorOptions) -> AnchorOptions,
    ) -> View {
        let options = options(AnchorOptions::default());

        effected(
            self,
            Effects {
                rotation: Some(degrees.into_prop()),
                anchor: options.anchor,
                hit_test_transformed: options.hit_test_transformed,
                ..Effects::default()
            },
        )
    }

    /// Scales what the view draws by `scale` on both axes about its centre, without changing its
    /// layout or where it is hit. 0 draws nothing.
    fn scale_effect(self, scale: impl IntoProp<f32>) -> View {
        self.scale_effect_with(scale, |options| options)
    }

    /// The same, about the point `options` say.
    fn scale_effect_with(
        self,
        scale: impl IntoProp<f32>,
        options: impl FnOnce(AnchorOptions) -> AnchorOptions,
    ) -> View {
        let scale = scale.into_prop();

        self.scale_effect_xy_with(scale.clone(), scale, options)
    }

    /// Scales by `x` across and `y` down.
    fn scale_effect_xy(self, x: impl IntoProp<f32>, y: impl IntoProp<f32>) -> View {
        self.scale_effect_xy_with(x, y, |options| options)
    }

    fn scale_effect_xy_with(
        self,
        x: impl IntoProp<f32>,
        y: impl IntoProp<f32>,
        options: impl FnOnce(AnchorOptions) -> AnchorOptions,
    ) -> View {
        let options = options(AnchorOptions::default());

        effected(
            self,
            Effects {
                scale: Some((x.into_prop(), y.into_prop())),
                anchor: options.anchor,
                hit_test_transformed: options.hit_test_transformed,
                ..Effects::default()
            },
        )
    }

    /// Skews (shears) what the view draws by `x_degrees` horizontally and `y_degrees` vertically
    /// about its centre, without changing its layout or where it is hit.
    fn skew_effect(self, x_degrees: impl IntoProp<f32>, y_degrees: impl IntoProp<f32>) -> View {
        self.skew_effect_with(x_degrees, y_degrees, |options| options)
    }

    /// The same, about the point `options` say.
    fn skew_effect_with(
        self,
        x_degrees: impl IntoProp<f32>,
        y_degrees: impl IntoProp<f32>,
        options: impl FnOnce(AnchorOptions) -> AnchorOptions,
    ) -> View {
        let options = options(AnchorOptions::default());

        effected(
            self,
            Effects {
                skew: Some((x_degrees.into_prop(), y_degrees.into_prop())),
                anchor: options.anchor,
                hit_test_transformed: options.hit_test_transformed,
                ..Effects::default()
            },
        )
    }

    /// Skews what the view draws horizontally by `degrees` about its centre.
    fn skew_x(self, degrees: impl IntoProp<f32>) -> View {
        self.skew_effect(degrees, 0.0)
    }

    /// Skews what the view draws vertically by `degrees` about its centre.
    fn skew_y(self, degrees: impl IntoProp<f32>) -> View {
        self.skew_effect(0.0, degrees)
    }

    /// Mirrors what the view draws horizontally about its centre.
    fn flip_horizontal(self) -> View {
        self.scale_effect_xy(-1.0, 1.0)
    }

    /// Mirrors what the view draws vertically about its centre.
    fn flip_vertical(self) -> View {
        self.scale_effect_xy(1.0, -1.0)
    }

    /// Applies a 2D affine `transform` to what the view draws about its centre, without changing
    /// its layout or where it is hit.
    fn transform_effect(self, transform: impl IntoProp<Transform2D>) -> View {
        self.transform_effect_with(transform, |options| options)
    }

    /// The same, about the point `options` say.
    fn transform_effect_with(
        self,
        transform: impl IntoProp<Transform2D>,
        options: impl FnOnce(AnchorOptions) -> AnchorOptions,
    ) -> View {
        let options = options(AnchorOptions::default());

        effected(
            self,
            Effects {
                transform: Some(transform.into_prop()),
                anchor: options.anchor,
                hit_test_transformed: options.hit_test_transformed,
                ..Effects::default()
            },
        )
    }

    /// Enables or disables transform-aware hit testing for transformed views in this subtree.
    ///
    /// When enabled, pointer coordinates are mapped through the inverse layer transform before hit
    /// testing and delivering pointer events to descendants.
    fn hit_test_transformed(self, enabled: impl IntoProp<bool>) -> View {
        use crate::environment::environment_ext::EnvironmentExt;

        self.environment::<HitTestTransformedKey>(enabled)
    }

    /// Where the view is among its siblings: higher is in front.
    fn z_index(self, z: impl IntoProp<f32>) -> View {
        effected(
            self,
            Effects {
                z_index: Some(z.into_prop()),
                ..Effects::default()
            },
        )
    }
}

impl<V: IntoView> EffectsExt for V {}

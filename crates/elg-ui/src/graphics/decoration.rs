//! Decoration: a second view drawn behind, in front of, or as a mask of a view, without changing
//! its layout.

use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::paint::{DisplayList, draw_bounds};
use crate::graphics::shapes::{IntoShape, Shape};
use crate::layout::{Layout, aligned_position};
use crate::tree::{ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{
    Alignment, LineCap, LineJoin, Point, ProposedSize, Rect, Size, StrokeAlignment, StrokeStyle,
};
use elg_paint::{BlendMode, ShapeStyle};
use elg_render::display::{Command, Layer};

/// Where the second view goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    /// Behind the content: hits go to the content first.
    Behind,
    /// In front of the content: hits go to the decoration first.
    InFront,
    /// In front of the content, outside its bounds without shifting layout or intercepting hits.
    Outline,
    /// In front of the content, and drawn as a focus ring is: what cuts the content leaves room for it.
    Ring,
    /// Not drawn itself: it limits the content to where it is, and takes no hits of its own.
    Mask,
}

struct DecorationElement {
    placement: Placement,
    alignment: Alignment,
}

impl DecorationElement {
    /// The content, which is the first child, and the decoration, which is the second.
    fn parts(layout: &Layout<'_>, id: ElementId) -> Option<(ElementId, ElementId)> {
        match layout.children(id).as_slice() {
            [content, decoration, ..] => Some((*content, *decoration)),
            _ => None,
        }
    }
}

impl ElementKind for DecorationElement {
    fn name(&self) -> &'static str {
        "Decoration"
    }

    fn is_about_the_first(&self) -> bool {
        true
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.detail = match self.placement {
            Placement::Behind => "Background",
            Placement::InFront | Placement::Ring => "Overlay",
            Placement::Outline => "Outline",
            Placement::Mask => "Mask",
        }
        .to_owned();
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        Self::parts(layout, id).map_or(Size::default(), |(content, _)| {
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
        let Some((content, decoration)) = Self::parts(layout, id) else {
            return;
        };

        layout.place(content, Point::new(bounds.x, bounds.y), proposal);

        // The decoration is offered exactly the content's size and aligned within it.
        let offer = ProposedSize {
            width: Some(bounds.width),
            height: Some(bounds.height),
        };
        let size = layout.size_that_fits(decoration, offer);

        layout.place(
            decoration,
            aligned_position(bounds, size, self.alignment),
            offer,
        );
    }

    fn wrapped_child(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        Self::parts(layout, id).map(|(content, _)| content)
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let Some((content, decoration)) = Self::parts(layout, id) else {
            return;
        };

        match self.placement {
            Placement::Behind => {
                let begin = list.mark();

                layout.paint(decoration, list);

                let before = list.mark();

                layout.paint(content, list);
                list.draw_rings_behind(begin, before);
            }
            Placement::InFront | Placement::Outline => {
                let begin = list.mark();

                layout.paint(content, list);

                let before = list.mark();

                layout.paint(decoration, list);
                list.draw_rings_behind(begin, before);
            }
            Placement::Ring => {
                let mut ring = list.scratch();

                layout.paint(content, list);
                layout.paint(decoration, &mut ring);
                list.absorb(&ring);

                if let Some(drawn) = draw_bounds(&ring.commands) {
                    let frame = layout.frame_of(id);
                    let reach = (frame.x - drawn.x)
                        .max(frame.y - drawn.y)
                        .max(drawn.max_x() - frame.max_x())
                        .max(drawn.max_y() - frame.max_y())
                        .max(0.0);

                    list.hold_ring(ring.commands, frame, reach);
                }
            }
            Placement::Mask => {
                // The content on its own, and the mask's alpha says what of it is kept.
                let mut shown = list.scratch();
                let mut mask = list.scratch();

                layout.paint(content, &mut shown);
                layout.paint(decoration, &mut mask);
                shown.draw_rings();
                mask.draw_rings();

                list.absorb(&shown);
                list.absorb(&mask);

                let Some(bounds) = draw_bounds(&shown.commands) else {
                    return;
                };

                list.commands.push(Command::Layer(Box::new(Layer {
                    bounds,
                    opacity: 1.0,
                    shadow: None,
                    inner_shadow: None,
                    blur: 0.0,
                    blur_opaque: false,
                    color_matrix: None,
                    blend: BlendMode::Normal,
                    transform: None,
                    mask: Some(mask.commands),
                    children: shown.commands,
                })));
            }
        }
    }

    fn hit_order(&self, mut children: Vec<ElementId>) -> Vec<ElementId> {
        match self.placement {
            Placement::InFront | Placement::Ring => {}
            Placement::Behind => children.reverse(),
            // The mask and outline take no hits of their own.
            Placement::Mask | Placement::Outline => children.truncate(1),
        }

        children
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        let Some((content, decoration)) = Self::parts(layout, id) else {
            return false;
        };

        match self.placement {
            Placement::InFront | Placement::Ring => {
                layout.hit_test(decoration, point, path) || layout.hit_test(content, point, path)
            }
            Placement::Outline => layout.hit_test(content, point, path),
            Placement::Mask => {
                // What the mask hits is not kept: it takes no hits, and limits the content's.
                let mut mask_path = Vec::new();

                layout.hit_test(decoration, point, &mut mask_path)
                    && layout.hit_test(content, point, path)
            }
            Placement::Behind => {
                layout.hit_test(content, point, path) || layout.hit_test(decoration, point, path)
            }
        }
    }
}

struct Decorated {
    content: View,
    decoration: View,
    placement: Placement,
    alignment: Alignment,
}

impl ViewNode for Decorated {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<Decorated>())
            .is_some_and(|other| {
                self.placement == other.placement
                    && self.alignment == other.alignment
                    && self.content.same_as(&other.content)
                    && self.decoration.same_as(&other.decoration)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(DecorationElement {
            placement: self.placement,
            alignment: self.alignment,
        });

        crate::view::update::watch_owned_children(context, id);

        let content = self.content.lower_owned(context);

        context.tree().attach(id, content);

        // A spacer in the decoration is not a spacer of the stack the view is in.
        let decoration = self.decoration.lower_owned(&context.with_spacer_axis(None));

        context.tree().attach(id, decoration);

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Decorated>()) else {
            return false;
        };

        let children = context.tree().children(id);
        let [content_id, decoration_id] = children[..] else {
            return false;
        };

        let placement = self.placement;
        let alignment = self.alignment;
        let updated = context
            .tree()
            .update_kind::<DecorationElement>(id, |element| {
                let change = if element.alignment != alignment {
                    crate::tree::Change::Layout
                } else if element.placement != placement {
                    crate::tree::Change::Paint
                } else {
                    crate::tree::Change::None
                };

                element.placement = placement;
                element.alignment = alignment;

                change
            })
            .is_some();

        if !updated {
            return false;
        }

        self.content
            .update_child(&old.content, id, content_id, context);
        self.decoration.update_child(
            &old.decoration,
            id,
            decoration_id,
            &context.with_spacer_axis(None),
        );

        true
    }
}

fn decorated(
    content: impl IntoView,
    decoration: impl IntoView,
    placement: Placement,
    alignment: Alignment,
) -> View {
    View::new(Decorated {
        content: content.into_view(),
        decoration: decoration.into_view(),
        placement,
        alignment,
    })
}

/// A view with a focus ring that its style draws, as that of a text field does, where others are given one.
pub(crate) fn ringed(content: impl IntoView, ring: impl IntoView) -> View {
    decorated(content, ring, Placement::Ring, Alignment::CENTER)
}

/// Where a view that is added to another is, in the space of it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DecorationOptions {
    pub alignment: Alignment,
}

#[crate::dot_helpers]
impl DecorationOptions {
    pub fn alignment(mut self, alignment: impl Into<Alignment>) -> Self {
        self.alignment = alignment.into();

        self
    }
}

/// What can mask a view: a view, or a colour or gradient that fills the frame. `Kind` only keeps
/// the two impls apart.
pub trait IntoMask<Kind> {
    /// The view that masks.
    fn into_mask(self) -> View;
}

/// The kind of a mask that is a fill.
pub struct FillMask;

/// The kind of a mask that is a view.
pub struct ViewMask;

impl<S: IntoProp<ShapeStyle>> IntoMask<FillMask> for S {
    fn into_mask(self) -> View {
        Shape::rectangle().fill(self).into_view()
    }
}

impl<V: IntoView> IntoMask<ViewMask> for V {
    fn into_mask(self) -> View {
        self.into_view()
    }
}

/// Options for a styled border on a view:
/// `.border(.accent, 2, shape: RoundedRectangle(8), dash: [6.0, 4.0], cap: .round)` in `elg!`.
#[derive(Clone)]
pub struct BorderOptions {
    pub shape: Shape,
    pub style: Option<StrokeStyle>,
    pub cap: Option<LineCap>,
    pub join: Option<LineJoin>,
    pub miter_limit: Option<f32>,
    pub dash: Option<Vec<f32>>,
    pub dash_phase: Option<Prop<f32>>,
    pub alignment: StrokeAlignment,
    pub double: Option<bool>,
}

impl Default for BorderOptions {
    fn default() -> Self {
        Self {
            shape: Shape::rectangle(),
            style: None,
            cap: None,
            join: None,
            miter_limit: None,
            dash: None,
            dash_phase: None,
            alignment: StrokeAlignment::Inside,
            double: None,
        }
    }
}

#[crate::dot_helpers]
impl BorderOptions {
    pub fn shape(mut self, shape: impl IntoShape) -> Self {
        self.shape = shape.into_shape();

        self
    }

    pub fn corner_radius(mut self, radius: impl Number) -> Self {
        self.shape = Shape::rounded_rectangle(radius.to_f32());

        self
    }

    pub fn style(mut self, style: StrokeStyle) -> Self {
        self.style = Some(style);

        self
    }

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
        self.alignment = alignment.into();

        self
    }

    pub fn double(mut self, double: bool) -> Self {
        self.double = Some(double);

        self
    }
}

/// Options for an outline drawn outside a view's layout bounds without shifting layout:
/// `.outline(.accent, 2, offset: 4, corner_radius: 8)` in `elg!`.
#[derive(Clone)]
pub struct OutlineOptions {
    /// Gap between the view's edge and the outline, in points (CSS `outline-offset`).
    pub offset: Prop<f32>,
    /// Shape the outline follows (default: rectangle).
    pub shape: Shape,
    /// Optional preset stroke style.
    pub style: Option<StrokeStyle>,
    pub cap: Option<LineCap>,
    pub join: Option<LineJoin>,
    pub miter_limit: Option<f32>,
    pub dash: Option<Vec<f32>>,
    pub dash_phase: Option<Prop<f32>>,
    pub double: Option<bool>,
}

impl Default for OutlineOptions {
    fn default() -> Self {
        Self {
            offset: Prop::Value(0.0),
            shape: Shape::rectangle(),
            style: None,
            cap: None,
            join: None,
            miter_limit: None,
            dash: None,
            dash_phase: None,
            double: None,
        }
    }
}

#[crate::dot_helpers]
impl OutlineOptions {
    pub fn offset(mut self, offset: impl IntoProp<f32>) -> Self {
        self.offset = offset.into_prop();

        self
    }

    pub fn shape(mut self, shape: impl IntoShape) -> Self {
        self.shape = shape.into_shape();

        self
    }

    pub fn corner_radius(mut self, radius: impl Number) -> Self {
        self.shape = Shape::rounded_rectangle(radius.to_f32());

        self
    }

    pub fn style(mut self, style: StrokeStyle) -> Self {
        self.style = Some(style);

        self
    }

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

    pub fn double(mut self, double: bool) -> Self {
        self.double = Some(double);

        self
    }
}

fn build_border_shape(
    paint: Prop<ShapeStyle>,
    width: Option<Prop<f32>>,
    base_style: Option<StrokeStyle>,
    options: BorderOptions,
) -> Shape {
    let mut style = options.style.or(base_style).unwrap_or_default();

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
    style.alignment = options.alignment;

    let mut shape = options.shape.stroke_styled(paint, style);

    if let Some(width) = width {
        shape = shape.stroke_width(width);
    }
    if let Some(phase) = options.dash_phase {
        shape = shape.dash_phase(phase);
    }

    shape
}

fn build_outline_shape(
    paint: Prop<ShapeStyle>,
    width: Option<Prop<f32>>,
    base_style: Option<StrokeStyle>,
    options: OutlineOptions,
) -> Shape {
    let mut style = options.style.or(base_style).unwrap_or_default();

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
    style.alignment = StrokeAlignment::Outside;

    let mut shape = options.shape.stroke_styled(paint, style);

    if let Some(width) = width {
        shape = shape.stroke_width(width);
    }
    if let Some(phase) = options.dash_phase {
        shape = shape.dash_phase(phase);
    }

    shape.outset(options.offset)
}

/// The modifiers that add a second view.
#[crate::dot_helpers]
pub trait DecorationExt: IntoView + Sized {
    /// A view behind this one, sized to it and centred.
    fn background_view(self, view: impl IntoView) -> View {
        self.background_aligned(view, Alignment::CENTER)
    }

    /// A view behind this one, sized to it and aligned.
    fn background_aligned(self, view: impl IntoView, alignment: impl Into<Alignment>) -> View {
        let alignment = alignment.into();

        decorated(self, view, Placement::Behind, alignment)
    }

    /// A view behind this one, placed as `options` say: `.background_view(view, alignment: .top)`.
    fn background_view_with(
        self,
        view: impl IntoView,
        options: impl FnOnce(DecorationOptions) -> DecorationOptions,
    ) -> View {
        let options = options(DecorationOptions::default());

        self.background_aligned(view, options.alignment)
    }

    /// A view in front of this one, placed as `options` say.
    fn overlay_with(
        self,
        view: impl IntoView,
        options: impl FnOnce(DecorationOptions) -> DecorationOptions,
    ) -> View {
        let options = options(DecorationOptions::default());

        self.overlay_aligned(view, options.alignment)
    }

    /// A mask placed as `options` say.
    fn mask_with<Kind>(
        self,
        mask: impl IntoMask<Kind>,
        options: impl FnOnce(DecorationOptions) -> DecorationOptions,
    ) -> View {
        let options = options(DecorationOptions::default());

        self.mask_aligned(mask.into_mask(), options.alignment)
    }

    /// A fill behind this view.
    fn background(self, style: impl IntoProp<ShapeStyle>) -> View {
        self.background_view(Shape::rectangle().fill(style))
    }

    /// A fill in the shape behind this view.
    fn background_in(self, style: impl IntoProp<ShapeStyle>, shape: impl IntoShape) -> View {
        self.background_view(shape.into_shape().fill(style))
    }

    /// A view in front of this one, sized to it and centred.
    fn overlay(self, view: impl IntoView) -> View {
        self.overlay_aligned(view, Alignment::CENTER)
    }

    /// A view in front of this one, sized to it and aligned.
    fn overlay_aligned(self, view: impl IntoView, alignment: impl Into<Alignment>) -> View {
        let alignment = alignment.into();

        decorated(self, view, Placement::InFront, alignment)
    }

    /// A line of `width` points inside the edge of this view. Accepts solid colours and gradients.
    fn border(self, style: impl IntoProp<ShapeStyle>, width: impl IntoProp<f32>) -> View {
        self.border_in(style, width, Shape::rectangle())
    }

    /// A line of `width` points inside the edge of `shape` over this view.
    fn border_in(
        self,
        style: impl IntoProp<ShapeStyle>,
        width: impl IntoProp<f32>,
        shape: impl IntoShape,
    ) -> View {
        self.overlay(shape.into_shape().stroke_border(style, width))
    }

    /// A border configured with `options`:
    /// `.border(.accent, 2, shape: RoundedRectangle(8), dash: [6.0, 4.0])` in `elg!`.
    fn border_with(
        self,
        style: impl IntoProp<ShapeStyle>,
        width: impl IntoProp<f32>,
        options: impl FnOnce(BorderOptions) -> BorderOptions,
    ) -> View {
        let options = options(BorderOptions::default());
        let border = build_border_shape(style.into_prop(), Some(width.into_prop()), None, options);

        self.overlay(border)
    }

    /// A styled border (dashed, dotted, double, etc.) inside the edge of this view.
    fn border_styled(self, style: impl IntoProp<ShapeStyle>, stroke: StrokeStyle) -> View {
        self.border_styled_in(style, stroke, Shape::rectangle())
    }

    /// A styled border inside the edge of `shape` over this view.
    fn border_styled_in(
        self,
        style: impl IntoProp<ShapeStyle>,
        stroke: StrokeStyle,
        shape: impl IntoShape,
    ) -> View {
        self.overlay(shape.into_shape().stroke_border_styled(style, stroke))
    }

    /// A styled border configured with `options`:
    /// `.border_styled(.accent, StrokeStyle::dashed(2.0, 6.0, 4.0), corner_radius: 8)` in `elg!`.
    fn border_styled_with(
        self,
        style: impl IntoProp<ShapeStyle>,
        stroke: StrokeStyle,
        options: impl FnOnce(BorderOptions) -> BorderOptions,
    ) -> View {
        let options = options(BorderOptions::default());
        let border = build_border_shape(style.into_prop(), None, Some(stroke), options);

        self.overlay(border)
    }

    /// An outline of `width` points drawn outside this view's bounds without shifting layout.
    fn outline(self, style: impl IntoProp<ShapeStyle>, width: impl IntoProp<f32>) -> View {
        self.outline_with(style, width, |options| options)
    }

    /// An outline configured with `options`:
    /// `.outline(.accent, 2, offset: 4, corner_radius: 8)` in `elg!`.
    fn outline_with(
        self,
        style: impl IntoProp<ShapeStyle>,
        width: impl IntoProp<f32>,
        options: impl FnOnce(OutlineOptions) -> OutlineOptions,
    ) -> View {
        let options = options(OutlineOptions::default());
        let ring = build_outline_shape(style.into_prop(), Some(width.into_prop()), None, options);

        decorated(self, ring, Placement::Outline, Alignment::CENTER)
    }

    /// A styled outline drawn outside this view's bounds without shifting layout.
    fn outline_styled(self, style: impl IntoProp<ShapeStyle>, stroke: StrokeStyle) -> View {
        self.outline_styled_with(style, stroke, |options| options)
    }

    /// A styled outline configured with `options`:
    /// `.outline_styled(.accent, StrokeStyle::dashed(2.0, 6.0, 4.0), offset: 4)` in `elg!`.
    fn outline_styled_with(
        self,
        style: impl IntoProp<ShapeStyle>,
        stroke: StrokeStyle,
        options: impl FnOnce(OutlineOptions) -> OutlineOptions,
    ) -> View {
        let options = options(OutlineOptions::default());
        let ring = build_outline_shape(style.into_prop(), None, Some(stroke), options);

        decorated(self, ring, Placement::Outline, Alignment::CENTER)
    }

    /// Shows this view only where `mask` is opaque. A view is sized to this one and centred; a
    /// colour or gradient fills its frame, so one from black to clear fades it out.
    fn mask<Kind>(self, mask: impl IntoMask<Kind>) -> View {
        self.mask_aligned(mask.into_mask(), Alignment::CENTER)
    }

    /// Shows this view only where `mask`, sized to it and aligned, is opaque.
    fn mask_aligned(self, mask: impl IntoView, alignment: impl Into<Alignment>) -> View {
        let alignment = alignment.into();

        decorated(self, mask, Placement::Mask, alignment)
    }
}

impl<V: IntoView> DecorationExt for V {}

/// How a backdrop blur adjusts what it blurs.
#[derive(Clone)]
pub struct BackdropOptions {
    /// 1 leaves the colours as they are, 0 is grey, above 1 is more vivid.
    pub saturation: Prop<f32>,
    /// Added to the brightness, 0 for none.
    pub brightness: Prop<f32>,
    /// How much film grain is added, 0 for none.
    pub noise: Prop<f32>,
}

impl Default for BackdropOptions {
    fn default() -> Self {
        Self {
            saturation: 1.0.into_prop(),
            brightness: 0.0.into_prop(),
            noise: 0.0.into_prop(),
        }
    }
}

#[crate::dot_helpers]
impl BackdropOptions {
    /// 1 leaves the colours as they are, 0 is grey, above 1 is more vivid.
    pub fn saturation(mut self, saturation: impl IntoProp<f32>) -> Self {
        self.saturation = saturation.into_prop();

        self
    }

    /// Added to the brightness, 0 for none.
    pub fn brightness(mut self, brightness: impl IntoProp<f32>) -> Self {
        self.brightness = brightness.into_prop();

        self
    }

    /// How much film grain is added, 0 for none.
    pub fn noise(mut self, noise: impl IntoProp<f32>) -> Self {
        self.noise = noise.into_prop();

        self
    }
}

/// The modifiers that blur what is behind a view.
#[crate::dot_helpers]
pub trait BackdropExt: IntoView + Sized {
    /// A blurred copy of what is behind this view, in its frame and behind it, `radius` points
    /// soft: what a tint behind the view lets through. Where the window is drawn with fewer effects
    /// it is the background colour of the theme instead.
    fn backdrop_blur(self, radius: impl IntoProp<f32>) -> View {
        self.backdrop_blur_with(radius, |options| options)
    }

    /// The same, with the adjustments that `options` makes to the defaults: `.backdrop_blur(30,
    /// saturation: 1.8)` in `elg!`.
    fn backdrop_blur_with(
        self,
        radius: impl IntoProp<f32>,
        options: impl FnOnce(BackdropOptions) -> BackdropOptions,
    ) -> View {
        self.backdrop_blur_in(radius, Shape::rectangle(), options)
    }

    /// The same in the shape given.
    fn backdrop_blur_in(
        self,
        radius: impl IntoProp<f32>,
        shape: impl IntoShape,
        options: impl FnOnce(BackdropOptions) -> BackdropOptions,
    ) -> View {
        let options = options(BackdropOptions::default());
        let radius: Prop<f32> = radius.into_prop();
        let style = Prop::from_environment(move |environment| {
            ShapeStyle::Backdrop(elg_paint::BackdropFill {
                blur: radius.get(environment),
                saturation: options.saturation.get(environment),
                brightness: options.brightness.get(environment),
                noise: options.noise.get(environment),
                tint: environment.color(crate::styles::theme::ThemeColor::Background),
            })
        });

        self.background_in(style, shape)
    }
}

impl<V: IntoView> BackdropExt for V {}

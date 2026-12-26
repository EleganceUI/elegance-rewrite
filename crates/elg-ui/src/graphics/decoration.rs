//! Decoration: a second view drawn behind, in front of, or as a mask of a view, without changing
//! its layout.

use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::paint::{DisplayList, draw_bounds, is_clear};
use crate::graphics::shapes::{IntoShape, Shape};
use crate::layout::{Layout, aligned_position};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::Animated;
use elg_geometry::{Alignment, BorderWidth, CornerRadii, Edges, Point, ProposedSize, Rect, Size};
use elg_paint::{BlendMode, Color, ShapeStyle};
use elg_render::display::{Command, Layer, RectCommand};

/// Where the second view goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    /// Behind the content: hits go to the content first.
    Behind,
    /// In front of the content: hits go to the decoration first.
    InFront,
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
            Placement::InFront => {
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
            // The mask takes no hits.
            Placement::Mask => children.truncate(1),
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

    /// A line of `width` inside the edge of this view (logical points or [`BorderWidth::Hairline`]).
    fn border(self, color: impl IntoProp<Color>, width: impl Into<BorderWidth>) -> View {
        self.border_in(color, width, Shape::rectangle())
    }

    /// A crisp 1-physical-pixel border inside the edge of this view.
    fn hairline_border(self, color: impl IntoProp<Color>) -> View {
        self.border(color, BorderWidth::Hairline)
    }

    /// A line of `width` inside the edge of `shape` over this view (logical points or
    /// [`BorderWidth::Hairline`]).
    fn border_in(
        self,
        color: impl IntoProp<Color>,
        width: impl Into<BorderWidth>,
        shape: impl IntoShape,
    ) -> View {
        self.overlay(shape.into_shape().stroke_border(color, width))
    }

    /// Draws borders along the selected `edges` inside this view's bounds without overlapping at
    /// corners. Supports solid colours, gradients, and [`BorderWidth::Hairline`] (1 physical pixel).
    fn border_edges(
        self,
        edges: impl Into<Edges>,
        style: impl IntoProp<ShapeStyle>,
        width: impl IntoProp<BorderWidth>,
    ) -> View {
        self.overlay(EdgeBorder {
            edges: edges.into(),
            style: style.into_prop(),
            width: width.into_prop(),
        })
    }

    /// Draws crisp 1-physical-pixel hairline borders along the selected `edges` inside this view's
    /// bounds.
    fn hairline_border_edges(
        self,
        edges: impl Into<Edges>,
        style: impl IntoProp<ShapeStyle>,
    ) -> View {
        self.border_edges(edges, style, BorderWidth::Hairline)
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

struct EdgeBorder {
    edges: Edges,
    style: Prop<ShapeStyle>,
    width: Prop<BorderWidth>,
}

impl IntoView for EdgeBorder {
    fn into_view(self) -> View {
        View::new(self)
    }
}

struct EdgeBorderElement {
    edges: Edges,
    style: Animated<ShapeStyle>,
    width: BorderWidth,
}

impl ElementKind for EdgeBorderElement {
    fn name(&self) -> &'static str {
        "EdgeBorder"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let mut names = Vec::new();
        if self.edges.contains(Edges::TOP) {
            names.push("top");
        }
        if self.edges.contains(Edges::LEADING) {
            names.push("leading");
        }
        if self.edges.contains(Edges::BOTTOM) {
            names.push("bottom");
        }
        if self.edges.contains(Edges::TRAILING) {
            names.push("trailing");
        }
        out.detail = if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(" | ")
        };
        let width_label = match self.width {
            BorderWidth::Hairline => "hairline".to_owned(),
            BorderWidth::Points(w) => format!("{w:.1} px"),
        };
        out.property("width", width_label);
        if let ShapeStyle::Color(color) = self.style.current() {
            out.swatch("color", color);
        }
        if self.style.animating() {
            out.badges.animating = true;
        }
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        proposal.replacing_unspecified(Size::default())
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame = layout.frame_of(id);
        let style = self.style.current();

        list.animating |= self.style.animating();

        if frame.is_empty() || self.edges == Edges::NONE || is_clear(&style) {
            return;
        }

        let scale = list.scale;
        let bw = self.width.resolve(scale);

        if bw <= 0.0 {
            return;
        }

        let snap = |value: f32| {
            if self.width.is_hairline() && scale.is_finite() && scale > 0.0 {
                (value * scale).round() / scale
            } else {
                value
            }
        };

        let (mut min_x, mut max_x) = (snap(frame.min_x()), snap(frame.max_x()));
        let (mut min_y, mut max_y) = (snap(frame.min_y()), snap(frame.max_y()));

        if max_x <= min_x {
            min_x = frame.min_x();
            max_x = frame.max_x();
        }
        if max_y <= min_y {
            min_y = frame.min_y();
            max_y = frame.max_y();
        }

        let w = (max_x - min_x).max(0.0);
        let h = (max_y - min_y).max(0.0);

        if w <= 0.0 || h <= 0.0 {
            return;
        }

        if self.edges == Edges::ALL
            && let ShapeStyle::Color(color) = style
        {
            list.commands.push(Command::Rect(RectCommand {
                rect: Rect::new(min_x, min_y, w, h),
                radii: CornerRadii::default(),
                fill: ShapeStyle::Color(Color::CLEAR),
                border: color,
                border_width: bw,
            }));

            return;
        }

        let top_h = if self.edges.contains(Edges::TOP) {
            bw.min(h)
        } else {
            0.0
        };
        let bottom_h = if self.edges.contains(Edges::BOTTOM) {
            bw.min((h - top_h).max(0.0))
        } else {
            0.0
        };
        let inner_y = min_y + top_h;
        let inner_h = (h - top_h - bottom_h).max(0.0);
        let leading_w = if self.edges.contains(Edges::LEADING) {
            bw.min(w)
        } else {
            0.0
        };
        let trailing_w = if self.edges.contains(Edges::TRAILING) {
            bw.min((w - leading_w).max(0.0))
        } else {
            0.0
        };

        let mut push_rect = |rect: Rect| {
            if rect.width > 0.0 && rect.height > 0.0 {
                list.commands.push(Command::Rect(RectCommand {
                    rect,
                    radii: CornerRadii::default(),
                    fill: style.clone(),
                    border: Color::CLEAR,
                    border_width: 0.0,
                }));
            }
        };

        if top_h > 0.0 {
            push_rect(Rect::new(min_x, min_y, w, top_h));
        }
        if bottom_h > 0.0 {
            push_rect(Rect::new(min_x, max_y - bottom_h, w, bottom_h));
        }
        if leading_w > 0.0 && inner_h > 0.0 {
            push_rect(Rect::new(min_x, inner_y, leading_w, inner_h));
        }
        if trailing_w > 0.0 && inner_h > 0.0 {
            push_rect(Rect::new(max_x - trailing_w, inner_y, trailing_w, inner_h));
        }
    }

    fn hit(&mut self, _: &mut Layout<'_>, _: ElementId, _: Point, _: &mut Vec<ElementId>) -> bool {
        false
    }
}

impl ViewNode for EdgeBorder {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<EdgeBorder>())
            .is_some_and(|other| {
                self.edges == other.edges && self.style == other.style && self.width == other.width
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(EdgeBorderElement {
            edges: self.edges,
            style: Animated::new(ShapeStyle::Color(Color::CLEAR)),
            width: BorderWidth::default(),
        });

        context.bind_animated_as(
            id,
            "style",
            self.style.clone(),
            |element: &mut EdgeBorderElement, style, animation| {
                crate::graphics::effects::glide(&mut element.style, style, animation)
            },
        );

        context.bind_as(
            id,
            "width",
            self.width.clone(),
            |element: &mut EdgeBorderElement, width| {
                if element.width == width {
                    Change::None
                } else {
                    element.width = width;

                    Change::Paint
                }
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
            .and_then(|old| old.downcast_ref::<EdgeBorder>())
        else {
            return false;
        };

        let edges = self.edges;
        let updated = context
            .tree()
            .update_kind::<EdgeBorderElement>(id, |element| {
                if element.edges == edges {
                    Change::None
                } else {
                    element.edges = edges;

                    Change::Paint
                }
            })
            .is_some();

        if !updated {
            return false;
        }

        let mut ok = true;

        if self.style != old.style {
            ok &= context.rebind::<EdgeBorderElement, ShapeStyle>(id, "style", self.style.clone());
        }
        if self.width != old.width {
            ok &= context.rebind::<EdgeBorderElement, BorderWidth>(id, "width", self.width.clone());
        }

        ok
    }
}

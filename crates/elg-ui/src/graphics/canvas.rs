//! Immediate-mode drawing: a view whose drawing is a function that is run each time the view is
//! drawn.

use crate::graphics::paint::{DisplayList, draw_bounds, translate};
use crate::graphics::shapes::{fill_command, stroke_command};
use crate::layout::Layout;
use crate::tree::{ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::{AppCode, run_app_code};
use elg_geometry::{
    CornerRadii, FillRule, Path, Point, ProposedSize, Rect, Size, StrokeStyle, Transform2D,
};
use elg_paint::{BlendMode, Color, LayerTransform, ShapeStyle};
use elg_reactive::{Tracker, tracker};
use elg_render::display::{Clip, Command, Layer, RectCommand};
use std::cell::Cell;
use std::rc::Rc;

enum Group {
    Clip {
        rect: Rect,
        radii: CornerRadii,
        children: Vec<Command>,
    },
    Transform {
        transform: Transform2D,
        children: Vec<Command>,
    },
}

/// Where the drawing of a canvas goes: its commands, in points from the top left corner of the
/// canvas. It is made for one run of the drawing function, and gone after it.
pub struct GraphicsContext {
    bounds: Rect,
    scale: f32,
    /// Open clip and transform scopes, innermost last.
    open: Vec<Group>,
    base: Vec<Command>,
    animating: bool,
}

impl GraphicsContext {
    fn new(bounds: Rect, scale: f32) -> Self {
        Self {
            bounds,
            scale,
            open: Vec::new(),
            base: Vec::new(),
            animating: false,
        }
    }

    /// The area to draw in, in points: the size of the canvas.
    pub fn size(&self) -> Size {
        self.bounds.size()
    }

    /// Pixels to a point.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The time of the frame, in seconds: the same for everything drawn in it.
    pub fn time() -> f64 {
        elg_animation::frame_time()
    }

    /// Asks for another frame after this one, to draw again. Ask in each drawing for as long as
    /// the drawing should go on moving.
    pub fn request_frame(&mut self) {
        self.animating = true;
    }

    fn push(&mut self, command: Command) {
        match self.open.last_mut() {
            Some(Group::Clip { children, .. } | Group::Transform { children, .. }) => {
                children.push(command);
            }
            None => self.base.push(command),
        }
    }

    fn extend(&mut self, commands: Vec<Command>) {
        match self.open.last_mut() {
            Some(Group::Clip { children, .. } | Group::Transform { children, .. }) => {
                children.extend(commands);
            }
            None => self.base.extend(commands),
        }
    }

    /// A rectangle filled with `color`.
    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        self.draw_rect(
            rect,
            CornerRadii::default(),
            ShapeStyle::Color(color),
            Color::CLEAR,
            0.0,
        );
    }

    /// A rectangle with rounded corners, each at most half its shorter side, filled with `color`.
    pub fn fill_rounded_rect(&mut self, rect: Rect, radii: CornerRadii, color: Color) {
        self.draw_rect(rect, radii, ShapeStyle::Color(color), Color::CLEAR, 0.0);
    }

    /// A line of `width` points inside the edge of a rectangle. A width below nothing is none.
    pub fn stroke_rect(&mut self, rect: Rect, color: Color, width: f32) {
        self.draw_rect(
            rect,
            CornerRadii::default(),
            ShapeStyle::Color(Color::CLEAR),
            color,
            width,
        );
    }

    /// The same for a rectangle with rounded corners.
    pub fn stroke_rounded_rect(
        &mut self,
        rect: Rect,
        radii: CornerRadii,
        color: Color,
        width: f32,
    ) {
        self.draw_rect(rect, radii, ShapeStyle::Color(Color::CLEAR), color, width);
    }

    /// A rectangle filled and given a line inside its edge, as one: `Color::CLEAR` for none.
    /// Nothing is drawn for one with no width or height.
    pub fn draw_rect(
        &mut self,
        rect: Rect,
        radii: CornerRadii,
        fill: ShapeStyle,
        border: Color,
        border_width: f32,
    ) {
        let finite = [rect.x, rect.y, rect.width, rect.height]
            .iter()
            .all(|v| v.is_finite());

        if !finite || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }

        let rect = Rect::new(
            rect.x + self.bounds.x,
            rect.y + self.bounds.y,
            rect.width,
            rect.height,
        );

        self.push(Command::Rect(RectCommand {
            rect,
            radii,
            fill,
            border,
            border_width: border_width.max(0.0),
        }));
    }

    /// The inside of `path`, filled with a colour or a gradient. Every subpath counts as closed. A
    /// gradient is spread across the box of the path.
    pub fn fill_path(&mut self, path: &Path, fill: impl Into<ShapeStyle>, rule: FillRule) {
        let origin = Point::new(self.bounds.x, self.bounds.y);

        if let Some(command) = fill_command(path, fill.into(), rule, origin, self.scale) {
            self.push(command);
        }
    }

    /// A line along `path`, with the caps, joins and dashes of `style`.
    pub fn stroke_path(&mut self, path: &Path, paint: impl Into<ShapeStyle>, style: &StrokeStyle) {
        let origin = Point::new(self.bounds.x, self.bounds.y);

        if let Some(command) = stroke_command(path, style, paint.into(), origin, self.scale) {
            self.push(command);
        }
    }

    /// What is drawn from now on, until the matching [`pop_clip`](Self::pop_clip), is cut to the
    /// rectangle. They nest.
    pub fn push_clip(&mut self, rect: Rect, radii: CornerRadii) {
        let rect = Rect::new(
            rect.x + self.bounds.x,
            rect.y + self.bounds.y,
            rect.width,
            rect.height,
        );

        self.open.push(Group::Clip {
            rect,
            radii,
            children: Vec::new(),
        });
    }

    /// Ends the clip that was pushed last. Does nothing when the innermost open scope is not a
    /// clip.
    pub fn pop_clip(&mut self) {
        if !matches!(self.open.last(), Some(Group::Clip { .. })) {
            return;
        }

        if let Some(Group::Clip {
            rect,
            radii,
            children,
        }) = self.open.pop()
        {
            self.push(Command::Clip(Clip {
                rect,
                radii,
                children,
            }));
        }
    }

    /// Transforms everything drawn until the matching [`pop_transform`](Self::pop_transform) by
    /// `transform`, in the canvas's local coordinates (origin at the top-left corner). Scopes nest
    /// with each other and with [`push_clip`](Self::push_clip).
    pub fn push_transform(&mut self, transform: Transform2D) {
        self.open.push(Group::Transform {
            transform,
            children: Vec::new(),
        });
    }

    /// Ends the transform pushed last. Does nothing when the innermost open scope is not a
    /// transform.
    pub fn pop_transform(&mut self) {
        if !matches!(self.open.last(), Some(Group::Transform { .. })) {
            return;
        }

        let Some(Group::Transform {
            transform,
            mut children,
        }) = self.open.pop()
        else {
            return;
        };

        if children.is_empty() || !transform.is_finite() || transform.determinant().abs() <= 1e-12 {
            return;
        }

        if transform.is_identity() {
            self.extend(children);

            return;
        }

        if transform.tx != 0.0 || transform.ty != 0.0 {
            translate(&mut children, transform.tx, transform.ty);
        }

        let pure_translation =
            transform.a == 1.0 && transform.b == 0.0 && transform.c == 0.0 && transform.d == 1.0;

        if pure_translation {
            self.extend(children);

            return;
        }

        let Some(bounds) = draw_bounds(&children) else {
            return;
        };
        let pivot = Point::new(self.bounds.x + transform.tx, self.bounds.y + transform.ty);

        self.push(Command::Layer(Box::new(Layer {
            bounds,
            opacity: 1.0,
            shadow: None,
            inner_shadow: None,
            blur: 0.0,
            blur_opaque: false,
            color_matrix: None,
            blend: BlendMode::Normal,
            transform: Some(LayerTransform::from_transform(transform, pivot)),
            mask: None,
            children,
        })));
    }

    /// Runs `draw` with `transform` pushed and automatically popped afterward.
    pub fn with_transform(&mut self, transform: Transform2D, draw: impl FnOnce(&mut Self)) {
        self.push_transform(transform);
        draw(self);
        self.pop_transform();
    }

    /// What was drawn, with any clips or transforms left open ended.
    fn finish(mut self) -> (Vec<Command>, bool) {
        while let Some(top) = self.open.last() {
            match top {
                Group::Clip { .. } => self.pop_clip(),
                Group::Transform { .. } => self.pop_transform(),
            }
        }

        (self.base, self.animating)
    }
}

struct CanvasElement {
    draw: Rc<dyn Fn(&mut GraphicsContext)>,
    /// What the drawing reads: it draws again when that changes.
    reads: Tracker,
}

impl ElementKind for CanvasElement {
    fn name(&self) -> &'static str {
        "Canvas"
    }

    /// What is proposed, and 10 points in a dimension that is left open.
    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        proposal.replacing_unspecified(Size::new(10.0, 10.0))
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame = layout.frame_of(id);
        let finite = [frame.x, frame.y, frame.width, frame.height]
            .iter()
            .all(|v| v.is_finite());

        if !finite || frame.width <= 0.0 || frame.height <= 0.0 {
            return;
        }

        let mut context = GraphicsContext::new(frame, list.scale);
        let draw = self.draw.clone();
        let drew = run_app_code(AppCode::Drawing, || {
            self.reads.track(|| draw(&mut context));
        });

        // A drawing that threw leaves nothing of what it drew before it did.
        if drew {
            let (commands, animating) = context.finish();

            list.commands.extend(commands);
            list.animating |= animating;
        }
    }

    /// All of its frame is hit.
    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        _: &mut Vec<ElementId>,
    ) -> bool {
        crate::events::contains(layout.frame_of(id), point)
    }
}

struct CanvasNode {
    draw: Rc<dyn Fn(&mut GraphicsContext)>,
}

impl ViewNode for CanvasNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        // The drawing is run when the canvas is painted, and what it reads is tracked then: when
        // any of it changes the canvas asks for a frame, which runs the drawing again.
        let element: Rc<Cell<Option<ElementId>>> = Rc::default();
        let (tree, slot) = (context.tree().downgrade(), element.clone());
        let reads = tracker(move || {
            if let (Some(id), Some(tree)) = (slot.get(), tree.upgrade()) {
                tree.invalidate_paint(id);
            }
        });
        let id = context.tree().insert(CanvasElement {
            draw: self.draw.clone(),
            reads,
        });

        element.set(Some(id));

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        if old
            .as_any()
            .and_then(|old| old.downcast_ref::<CanvasNode>())
            .is_none()
        {
            return false;
        }

        let draw = self.draw.clone();

        context
            .tree()
            .update_kind::<CanvasElement>(id, |element| {
                if Rc::ptr_eq(&element.draw, &draw) {
                    return crate::tree::Change::None;
                }

                element.draw = draw;

                crate::tree::Change::Paint
            })
            .is_some()
    }
}

/// Immediate-mode drawing: `draw` runs each time the canvas is drawn, with its laid-out frame, and
/// only then. Nothing is drawn while it reads state that has not changed: when something it read
/// changes, the canvas draws again in the next frame. Coordinates are points from its top left
/// corner. It takes what is proposed to it, and 10 points where a dimension is left open.
///
/// `draw` runs while the window is being drawn: it must not change views or state of the window.
pub fn canvas(draw: impl Fn(&mut GraphicsContext) + 'static) -> View {
    View::new(CanvasNode {
        draw: Rc::new(draw),
    })
    .into_view()
}

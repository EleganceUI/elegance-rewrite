//! Modifiers that take part in layout: they wrap one view and decide what it is offered, what size
//! the whole has, and where the view goes.

use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::paint::DisplayList;
use crate::layout::{Layout, aligned_position};
use crate::scroll::{ScrollInfo, ScrollInfoKey};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::update::update_only_child;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::{AppCode, run_app_code, throw_usage};
use elg_geometry::{Alignment, Axis, EdgeInsets, Edges, Point, ProposedSize, Rect, Size};
use elg_reactive::{Binding, untrack};
use std::rc::Rc;

/// Which axes a responsive layout modifier or container constrains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutAxes {
    /// Horizontal axis only.
    Horizontal,
    /// Vertical axis only.
    Vertical,
    /// Both horizontal and vertical axes.
    #[default]
    Both,
}

impl LayoutAxes {
    pub const fn contains_horizontal(self) -> bool {
        matches!(self, Self::Horizontal | Self::Both)
    }

    pub const fn contains_vertical(self) -> bool {
        matches!(self, Self::Vertical | Self::Both)
    }
}

impl From<Axis> for LayoutAxes {
    fn from(axis: Axis) -> Self {
        match axis {
            Axis::Horizontal => Self::Horizontal,
            Axis::Vertical => Self::Vertical,
        }
    }
}

/// The view a modifier wraps, as the modifier sees it. It names an element of the pass it was
/// given in, and is for use there: it is not to be kept.
#[derive(Debug, Clone, Copy)]
pub struct LayoutChild(ElementId);

impl LayoutChild {
    pub(crate) fn new(element: ElementId) -> Self {
        Self(element)
    }

    pub(crate) fn element(&self) -> ElementId {
        self.0
    }

    /// How much room a stack gives the view before others: higher first.
    pub fn layout_priority(&self, layout: &mut Layout<'_>) -> f32 {
        layout.layout_priority(self.0)
    }

    /// Whether the view is flexible space.
    pub fn is_spacer(&self, layout: &mut Layout<'_>) -> bool {
        layout.is_spacer(self.0)
    }

    /// What a grid reads of the view.
    pub(crate) fn grid_cell(&self, layout: &mut Layout<'_>) -> crate::stacks::grid_view::GridCell {
        layout.grid_cell(self.0)
    }

    /// The size the view takes for `proposal`.
    pub fn size_that_fits(&self, layout: &mut Layout<'_>, proposal: ProposedSize) -> Size {
        layout.size_that_fits(self.0, proposal)
    }

    /// Puts the view at `position`, offered `proposal`.
    pub fn place(&self, layout: &mut Layout<'_>, position: Point, proposal: ProposedSize) {
        layout.place(self.0, position, proposal);
    }

    /// Distance from this child's top edge to its first (`last == false`) or last (`last == true`)
    /// text baseline for `proposal`, or `None` when it has no text baseline.
    pub fn text_baseline(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        layout.text_baseline(self.0, proposal, last)
    }
}

/// Takes part in layout, wrapping one view (padding, frame, ...).
///
/// What a modifier answers is kept for each proposal until the layout of the view or of something
/// inside it is invalidated, so it must depend on nothing but the proposal and what it asks of its
/// content.
pub trait LayoutModifier: 'static {
    /// The name that a tool that shows the tree gives the view of this modifier: that of its type,
    /// without its path and the word "Modifier" it ends with.
    fn inspect_name(&self) -> String {
        let full = std::any::type_name::<Self>();
        let short = full.rsplit("::").next().unwrap_or(full);

        short.strip_suffix("Modifier").unwrap_or(short).to_owned()
    }

    /// Reports modifier-specific properties and metrics for the inspector.
    fn inspect(&self, _out: &mut crate::accessibility::inspect::Inspection) {}

    /// Whether this modifier lays out as `other`, a modifier of any kind, does: what keeps the elements of a view
    /// that it modifies (`ViewNode::same_as`). False unless it is known.
    fn same_as(&self, _other: &dyn std::any::Any) -> bool {
        false
    }

    /// The size of the modified view for `proposal`, usually from measuring `content`.
    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
    ) -> Size;

    /// Places `content` within `bounds`, which has the size this modifier reported for `proposal`.
    fn place(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        content: LayoutChild,
    );

    /// A priority of its own for the modified view, which otherwise has its content's.
    fn layout_priority(&self) -> Option<f32> {
        None
    }

    /// The size that the modified view keeps as a pane of a split view, which otherwise is its content's.
    fn pane_size(&self) -> Option<Binding<Option<f32>>> {
        None
    }

    /// What a grid reads of the view that it adds to what its content has.
    fn grid_cell(&self) -> Option<crate::stacks::grid_view::GridCell> {
        None
    }

    /// Distance from this modified view's top edge to its first (`last == false`) or last
    /// (`last == true`) text baseline for `proposal`, or `None` when it has none.
    fn text_baseline(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
        last: bool,
    ) -> Option<f32> {
        content.text_baseline(layout, proposal, last)
    }
}

/// Hosts a modifier. A modifier that panics is reported once, and the view has no size and its
/// content is not placed until the layout of it or of something inside it is invalidated.
struct LayoutModifierElement {
    modifier: Rc<dyn LayoutModifier>,
    failed: bool,
}

impl LayoutModifierElement {
    fn content(layout: &Layout<'_>, element: ElementId) -> Option<LayoutChild> {
        layout.children(element).first().copied().map(LayoutChild)
    }
}

impl ElementKind for LayoutModifierElement {
    fn name(&self) -> &'static str {
        "LayoutModifier"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.name = self.modifier.inspect_name();
        self.modifier.inspect(out);
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let Some(content) = Self::content(layout, id) else {
            return Size::default();
        };

        if self.failed {
            return Size::default();
        }

        let mut size = Size::default();

        self.failed = !run_app_code(AppCode::Layout, || {
            size = self.modifier.size_that_fits(layout, proposal, content);
        });

        if self.failed { Size::default() } else { size }
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        let Some(content) = Self::content(layout, id) else {
            return;
        };

        if self.failed {
            return;
        }

        self.failed = !run_app_code(AppCode::Layout, || {
            self.modifier.place(layout, bounds, proposal, content);
        });
    }

    fn layout_invalidated(&mut self) {
        self.failed = false;
    }

    fn text_baseline(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let content = Self::content(layout, id)?;
        if self.failed {
            return None;
        }

        let mut baseline = None;

        self.failed = !run_app_code(AppCode::Layout, || {
            baseline = self.modifier.text_baseline(layout, proposal, content, last);
        });

        if self.failed { None } else { baseline }
    }

    fn pane_size(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
    ) -> Option<Binding<Option<f32>>> {
        let mut own = None;

        // Its answer is app code: a panic is reported and counts as none.
        run_app_code(AppCode::Layout, || own = self.modifier.pane_size());

        own.or_else(|| {
            Self::content(layout, id).and_then(|content| layout.pane_size(content.element()))
        })
    }

    fn layout_priority(&mut self, layout: &mut Layout<'_>, id: ElementId) -> f32 {
        let mut own = None;

        // Its answer is app code: a panic is reported and counts as none.
        run_app_code(AppCode::Layout, || own = self.modifier.layout_priority());

        match own {
            Some(priority) => priority,
            None => {
                Self::content(layout, id).map_or(0.0, |content| content.layout_priority(layout))
            }
        }
    }

    fn is_spacer(&mut self, layout: &mut Layout<'_>, id: ElementId) -> bool {
        Self::content(layout, id).is_some_and(|content| content.is_spacer(layout))
    }

    fn grid_cell(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
    ) -> crate::stacks::grid_view::GridCell {
        let mut own = None;

        // Its answer is app code: a panic is reported and counts as none.
        run_app_code(AppCode::Layout, || own = self.modifier.grid_cell());

        let inner = Self::content(layout, id)
            .map_or_else(Default::default, |content| content.grid_cell(layout));

        own.unwrap_or_default().over(inner)
    }

    fn z_index(&mut self, layout: &mut Layout<'_>, id: ElementId) -> f32 {
        layout
            .children(id)
            .first()
            .map_or(0.0, |&content| layout.z_index(content))
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if self.failed {
            return;
        }

        if let Some(&content) = layout.children(id).first() {
            layout.paint(content, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        if self.failed {
            return false;
        }

        match layout.children(id).first() {
            Some(&content) => layout.hit_test(content, point, path),
            None => false,
        }
    }
}

struct Modified {
    content: View,
    modifier: Rc<dyn LayoutModifier>,
    /// The modifier as `Any`, for the `same_as` of a modifier of its kind.
    any: Rc<dyn std::any::Any>,
}

impl ViewNode for Modified {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<Modified>())
            .is_some_and(|other| {
                self.modifier.same_as(other.any.as_ref()) && self.content.same_as(&other.content)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
    /// Takes the new modifier, of whatever kind, and updates the content.
    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Modified>()) else {
            return false;
        };

        if !self.modifier.same_as(old.any.as_ref()) {
            let modifier = self.modifier.clone();

            context
                .tree()
                .update_kind::<LayoutModifierElement>(id, |element| {
                    element.modifier = modifier;
                    element.failed = false;

                    Change::Layout
                });
        }

        update_only_child(&self.content, &old.content, id, context)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(LayoutModifierElement {
            modifier: self.modifier.clone(),
            failed: false,
        });

        crate::view::update::watch_owned_children(context, id);

        let content = self.content.lower_owned(context);

        context.tree().attach(id, content);

        id
    }
}

/// A frame of one fixed size that follows state: the size is read where the view is laid out, and
/// the view is laid out again when it changes.
struct SizedFrame {
    content: View,
    size: Prop<Size>,
    alignment: Alignment,
}

impl ViewNode for SizedFrame {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<SizedFrame>())
            .is_some_and(|other| {
                self.size == other.size
                    && self.alignment == other.alignment
                    && self.content.same_as(&other.content)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        old.as_any()
            .and_then(|old| old.downcast_ref::<SizedFrame>())
            .filter(|old| old.alignment == self.alignment)
            .is_some_and(|old| {
                context.rebind::<LayoutModifierElement, Size>(id, "size", self.size.clone())
                    && update_only_child(&self.content, &old.content, id, context)
            })
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(LayoutModifierElement {
            modifier: Rc::new(FrameModifier::default()),
            failed: false,
        });
        let alignment = self.alignment;

        context.bind_as(
            id,
            "size",
            self.size.clone(),
            move |element: &mut LayoutModifierElement, size| {
                let length = |length: f32| {
                    if length.is_finite() {
                        length.max(0.0)
                    } else {
                        0.0
                    }
                };
                let options = ResolvedFrame {
                    width: Some(length(size.width)),
                    height: Some(length(size.height)),
                    alignment,
                };

                element.modifier = Rc::new(FrameModifier { options });

                Change::Layout
            },
        );

        crate::view::update::watch_owned_children(context, id);

        let content = self.content.lower_owned(context);

        context.tree().attach(id, content);

        id
    }
}

/// The proposal with `insets` taken off, never below 0; a side that is not proposed stays so.
fn sanitize_insets(insets: EdgeInsets) -> EdgeInsets {
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };

    EdgeInsets {
        top: finite(insets.top),
        leading: finite(insets.leading),
        bottom: finite(insets.bottom),
        trailing: finite(insets.trailing),
    }
}

fn inset(proposal: ProposedSize, insets: EdgeInsets) -> ProposedSize {
    let insets = sanitize_insets(insets);
    let shrink = |length: Option<f32>, amount: f32| {
        length.map(|length| {
            if length.is_nan() {
                0.0
            } else {
                (length - amount).max(0.0)
            }
        })
    };

    ProposedSize {
        width: shrink(proposal.width, insets.leading + insets.trailing),
        height: shrink(proposal.height, insets.top + insets.bottom),
    }
}

/// Space around the content: it is offered the proposal less the insets, and the view is its size
/// plus the insets. The insets can change.
struct PaddingElement {
    insets: EdgeInsets,
}

impl ElementKind for PaddingElement {
    fn name(&self) -> &'static str {
        "Padding"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let insets = self.insets;

        out.metrics.padding = Some(insets);
        out.property(
            "insets",
            format!(
                "top {:.0}, leading {:.0}, bottom {:.0}, trailing {:.0}",
                insets.top, insets.leading, insets.bottom, insets.trailing
            ),
        );
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let Some(&content) = layout.children(id).first() else {
            return Size::new(
                self.insets.leading + self.insets.trailing,
                self.insets.top + self.insets.bottom,
            );
        };

        let size = layout.size_that_fits(content, inset(proposal, self.insets));

        Size::new(
            size.width + self.insets.leading + self.insets.trailing,
            size.height + self.insets.top + self.insets.bottom,
        )
    }

    fn wrapped_child(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }

    fn text_baseline(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let content = layout.children(id).first().copied()?;

        layout
            .text_baseline(content, inset(proposal, self.insets), last)
            .map(|y| y + self.insets.top)
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(&content) = layout.children(id).first() {
            layout.paint(content, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        match layout.children(id).first() {
            Some(&content) => layout.hit_test(content, point, path),
            None => false,
        }
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        if let Some(&content) = layout.children(id).first() {
            let position = Point::new(bounds.x + self.insets.leading, bounds.y + self.insets.top);

            layout.place(content, position, inset(proposal, self.insets));
        }
    }
}

struct Padded {
    content: View,
    insets: Prop<EdgeInsets>,
}

impl ViewNode for Padded {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<Padded>())
            .is_some_and(|other| {
                self.insets == other.insets && self.content.same_as(&other.content)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        old.as_any()
            .and_then(|old| old.downcast_ref::<Padded>())
            .is_some_and(|old| {
                context.rebind::<PaddingElement, EdgeInsets>(id, "insets", self.insets.clone())
                    && update_only_child(&self.content, &old.content, id, context)
            })
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(PaddingElement {
            insets: EdgeInsets::default(),
        });

        context.bind_as(
            id,
            "insets",
            self.insets.clone(),
            |padding: &mut PaddingElement, insets| {
                let insets = sanitize_insets(insets);

                if padding.insets == insets {
                    return Change::None;
                }

                padding.insets = insets;

                Change::Layout
            },
        );

        crate::view::update::watch_owned_children(context, id);

        let content = self.content.lower_owned(context);

        context.tree().attach(id, content);

        id
    }
}

/// What a frame of fixed dimensions is made of: set dimensions are the frame's and what the content
/// is offered, unset ones follow the content. The content is aligned in it. Dimensions accept
/// static numbers or reactive props (`State<f32>`, closures, `Prop<f32>`).
///
/// A range on an axis, from a minimum, an ideal or a maximum length, makes it a flexible frame
/// (see [`FlexibleFrameOptions`]) in which a set width or height is both bounds of that axis.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FrameOptions {
    pub width: Option<Prop<f32>>,
    pub height: Option<Prop<f32>>,
    pub alignment: Alignment,
    pub min_width: Option<Prop<f32>>,
    pub ideal_width: Option<Prop<f32>>,
    pub max_width: Option<Prop<f32>>,
    pub min_height: Option<Prop<f32>>,
    pub ideal_height: Option<Prop<f32>>,
    pub max_height: Option<Prop<f32>>,
}

#[crate::dot_helpers]
impl FrameOptions {
    pub fn width(mut self, width: impl IntoProp<f32>) -> Self {
        self.width = Some(width.into_prop());

        self
    }

    pub fn height(mut self, height: impl IntoProp<f32>) -> Self {
        self.height = Some(height.into_prop());

        self
    }

    pub fn alignment(mut self, alignment: impl Into<Alignment>) -> Self {
        self.alignment = alignment.into();

        self
    }

    /// At least this wide.
    pub fn min_width(mut self, width: impl IntoProp<f32>) -> Self {
        self.min_width = Some(width.into_prop());

        self
    }

    /// The width taken where nothing is offered.
    pub fn ideal_width(mut self, width: impl IntoProp<f32>) -> Self {
        self.ideal_width = Some(width.into_prop());

        self
    }

    /// At most this wide; `.infinity` fills what is offered.
    pub fn max_width(mut self, width: impl IntoProp<f32>) -> Self {
        self.max_width = Some(width.into_prop());

        self
    }

    pub fn min_height(mut self, height: impl IntoProp<f32>) -> Self {
        self.min_height = Some(height.into_prop());

        self
    }

    pub fn ideal_height(mut self, height: impl IntoProp<f32>) -> Self {
        self.ideal_height = Some(height.into_prop());

        self
    }

    pub fn max_height(mut self, height: impl IntoProp<f32>) -> Self {
        self.max_height = Some(height.into_prop());

        self
    }

    /// Whether any length is a range.
    fn is_flexible(&self) -> bool {
        [
            &self.min_width,
            &self.ideal_width,
            &self.max_width,
            &self.min_height,
            &self.ideal_height,
            &self.max_height,
        ]
        .iter()
        .any(|slot| slot.is_some())
    }

    /// The same as a flexible frame, in which a set width or height is the only length of its axis.
    fn flexible(self) -> FlexibleFrameOptions {
        let (width, height) = (self.width, self.height);

        FlexibleFrameOptions {
            min_width: width.clone().or(self.min_width),
            ideal_width: width.clone().or(self.ideal_width),
            max_width: width.or(self.max_width),
            min_height: height.clone().or(self.min_height),
            ideal_height: height.clone().or(self.ideal_height),
            max_height: height.or(self.max_height),
            alignment: self.alignment,
        }
    }
}

/// Converts an optional reactive length into a reactive optional length for binding.
fn option_prop(prop: &Option<Prop<f32>>) -> Prop<Option<f32>> {
    match prop {
        None => Prop::Value(None),
        Some(Prop::Value(v)) => Prop::Value(Some(*v)),
        Some(Prop::Reactive(function)) => {
            let function = function.clone();
            Prop::from_fn(move || Some(function()))
        }
        Some(Prop::FromEnvironment(function)) => {
            let function = function.clone();
            Prop::from_environment(move |environment| Some(function(environment)))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct ResolvedFrame {
    width: Option<f32>,
    height: Option<f32>,
    alignment: Alignment,
}

#[derive(Default, PartialEq)]
struct FrameModifier {
    options: ResolvedFrame,
}

fn finite_non_negative(value: Option<f32>) -> Option<f32> {
    value.filter(|v| v.is_finite()).map(|v| v.max(0.0))
}

fn non_nan_non_negative(value: Option<f32>) -> Option<f32> {
    value.filter(|v| !v.is_nan()).map(|v| v.max(0.0))
}

impl FrameModifier {
    fn width(&self) -> Option<f32> {
        finite_non_negative(self.options.width)
    }

    fn height(&self) -> Option<f32> {
        finite_non_negative(self.options.height)
    }

    fn content_proposal(&self, proposal: ProposedSize) -> ProposedSize {
        ProposedSize {
            width: self.width().or(proposal.width),
            height: self.height().or(proposal.height),
        }
    }
}

impl LayoutModifier for FrameModifier {
    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        if let Some(w) = self.width() {
            out.property("width", format!("{w:.0}"));
        }
        if let Some(h) = self.height() {
            out.property("height", format!("{h:.0}"));
        }
        out.property("alignment", format!("{:?}", self.options.alignment));
    }

    fn same_as(&self, other: &dyn std::any::Any) -> bool {
        crate::view::same_value(self, other)
    }

    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
    ) -> Size {
        let size = content.size_that_fits(layout, self.content_proposal(proposal));

        Size::new(
            self.width().unwrap_or(size.width),
            self.height().unwrap_or(size.height),
        )
    }

    fn place(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        content: LayoutChild,
    ) {
        let offer = self.content_proposal(proposal);
        let size = content.size_that_fits(layout, offer);

        content.place(
            layout,
            aligned_position(bounds, size, self.options.alignment),
            offer,
        );
    }

    fn text_baseline(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
        last: bool,
    ) -> Option<f32> {
        let offer = self.content_proposal(proposal);
        let child_size = content.size_that_fits(layout, offer);
        let own_size = Size::new(
            self.width().unwrap_or(child_size.width),
            self.height().unwrap_or(child_size.height),
        );
        let pos = aligned_position(
            Rect::new(0.0, 0.0, own_size.width, own_size.height),
            child_size,
            self.options.alignment,
        );

        content
            .text_baseline(layout, offer, last)
            .map(|y| pos.y + y)
    }
}

struct FixedFrameElement {
    options: ResolvedFrame,
}

impl FixedFrameElement {
    fn content(layout: &Layout<'_>, id: ElementId) -> Option<LayoutChild> {
        layout.children(id).first().copied().map(LayoutChild)
    }

    fn modifier(&self) -> FrameModifier {
        FrameModifier {
            options: self.options,
        }
    }
}

impl ElementKind for FixedFrameElement {
    fn name(&self) -> &'static str {
        "Frame"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        self.modifier().inspect(out);
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let Some(content) = Self::content(layout, id) else {
            return Size::default();
        };

        self.modifier().size_that_fits(layout, proposal, content)
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        if let Some(content) = Self::content(layout, id) {
            self.modifier().place(layout, bounds, proposal, content);
        }
    }

    fn text_baseline(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let content = Self::content(layout, id)?;

        self.modifier()
            .text_baseline(layout, proposal, content, last)
    }

    fn layout_priority(&mut self, layout: &mut Layout<'_>, id: ElementId) -> f32 {
        Self::content(layout, id).map_or(0.0, |content| content.layout_priority(layout))
    }

    fn pane_size(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
    ) -> Option<Binding<Option<f32>>> {
        Self::content(layout, id).and_then(|content| layout.pane_size(content.element()))
    }

    fn grid_cell(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
    ) -> crate::stacks::grid_view::GridCell {
        Self::content(layout, id).map_or_else(Default::default, |content| content.grid_cell(layout))
    }

    fn is_spacer(&mut self, layout: &mut Layout<'_>, id: ElementId) -> bool {
        Self::content(layout, id).is_some_and(|content| content.is_spacer(layout))
    }

    fn z_index(&mut self, layout: &mut Layout<'_>, id: ElementId) -> f32 {
        layout
            .children(id)
            .first()
            .map_or(0.0, |&content| layout.z_index(content))
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(&content) = layout.children(id).first() {
            layout.paint(content, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        layout
            .children(id)
            .first()
            .is_some_and(|&content| layout.hit_test(content, point, path))
    }
}

struct Framed {
    content: View,
    width: Option<Prop<f32>>,
    height: Option<Prop<f32>>,
    alignment: Alignment,
}

impl ViewNode for Framed {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<Framed>())
            .is_some_and(|other| {
                self.width == other.width
                    && self.height == other.height
                    && self.alignment == other.alignment
                    && self.content.same_as(&other.content)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(FixedFrameElement {
            options: ResolvedFrame {
                width: None,
                height: None,
                alignment: self.alignment,
            },
        });

        context.bind_as(
            id,
            "width",
            option_prop(&self.width),
            |element: &mut FixedFrameElement, width| {
                let width = finite_non_negative(width);

                if element.options.width == width {
                    return Change::None;
                }

                element.options.width = width;

                Change::Layout
            },
        );
        context.bind_as(
            id,
            "height",
            option_prop(&self.height),
            |element: &mut FixedFrameElement, height| {
                let height = finite_non_negative(height);

                if element.options.height == height {
                    return Change::None;
                }

                element.options.height = height;

                Change::Layout
            },
        );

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
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Framed>()) else {
            return false;
        };

        if self.alignment != old.alignment {
            let alignment = self.alignment;

            if context
                .tree()
                .update_kind::<FixedFrameElement>(id, |element| {
                    element.options.alignment = alignment;

                    Change::Layout
                })
                .is_none()
            {
                return false;
            }
        }

        let mut ok = true;

        if self.width != old.width || self.width.as_ref().is_some_and(Prop::needs_environment) {
            ok &= context.rebind::<FixedFrameElement, Option<f32>>(
                id,
                "width",
                option_prop(&self.width),
            );
        }

        if self.height != old.height || self.height.as_ref().is_some_and(Prop::needs_environment) {
            ok &= context.rebind::<FixedFrameElement, Option<f32>>(
                id,
                "height",
                option_prop(&self.height),
            );
        }

        ok && update_only_child(&self.content, &old.content, id, context)
    }
}

/// A frame whose size is a range: the offer clamped to the bounds, and a bound that is not set
/// taken from the content. The content is offered the clamped offer, or the ideal length where
/// there is no offer, and is aligned in the frame. Each bound accepts a static number or reactive
/// prop.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FlexibleFrameOptions {
    pub min_width: Option<Prop<f32>>,
    pub ideal_width: Option<Prop<f32>>,
    pub max_width: Option<Prop<f32>>,
    pub min_height: Option<Prop<f32>>,
    pub ideal_height: Option<Prop<f32>>,
    pub max_height: Option<Prop<f32>>,
    pub alignment: Alignment,
}

#[crate::dot_helpers]
impl FlexibleFrameOptions {
    pub fn min_width(mut self, width: impl IntoProp<f32>) -> Self {
        self.min_width = Some(width.into_prop());

        self
    }

    pub fn ideal_width(mut self, width: impl IntoProp<f32>) -> Self {
        self.ideal_width = Some(width.into_prop());

        self
    }

    pub fn max_width(mut self, width: impl IntoProp<f32>) -> Self {
        self.max_width = Some(width.into_prop());

        self
    }

    pub fn min_height(mut self, height: impl IntoProp<f32>) -> Self {
        self.min_height = Some(height.into_prop());

        self
    }

    pub fn ideal_height(mut self, height: impl IntoProp<f32>) -> Self {
        self.ideal_height = Some(height.into_prop());

        self
    }

    pub fn max_height(mut self, height: impl IntoProp<f32>) -> Self {
        self.max_height = Some(height.into_prop());

        self
    }

    pub fn alignment(mut self, alignment: impl Into<Alignment>) -> Self {
        self.alignment = alignment.into();

        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct ResolvedFlexibleFrame {
    min_width: Option<f32>,
    ideal_width: Option<f32>,
    max_width: Option<f32>,
    min_height: Option<f32>,
    ideal_height: Option<f32>,
    max_height: Option<f32>,
    alignment: Alignment,
}

/// The offer a flexible frame passes on on one axis: clamped into the bounds, and the ideal length
/// where nothing is offered.
fn clamp_proposal(
    proposed: Option<f32>,
    min: Option<f32>,
    ideal: Option<f32>,
    max: Option<f32>,
) -> Option<f32> {
    let min = finite_non_negative(min);
    let ideal = finite_non_negative(ideal);
    let max = non_nan_non_negative(max);
    let Some(mut length) = proposed.filter(|v| !v.is_nan()) else {
        return ideal;
    };

    if let Some(min) = min {
        length = length.max(min);
    }

    if let Some(max) = max {
        length = length.min(max);
    }

    Some(length)
}

/// A flexible frame's own length on one axis: the offer, or the ideal length, or the content's,
/// clamped into the bounds. A bound that is not set is the content's, so a frame with only a
/// maximum fills the offer up to it and one with only a minimum is at least that.
fn resolve_length(
    proposed: Option<f32>,
    min: Option<f32>,
    ideal: Option<f32>,
    max: Option<f32>,
    content: f32,
) -> f32 {
    let min = finite_non_negative(min);
    let ideal = finite_non_negative(ideal);
    let max = non_nan_non_negative(max);
    let proposed = proposed.filter(|v| !v.is_nan());
    let content = if content.is_finite() {
        content.max(0.0)
    } else {
        0.0
    };
    let target = proposed.unwrap_or_else(|| ideal.unwrap_or(content));

    if min.is_none() && max.is_none() {
        return if proposed.is_some() { content } else { target };
    }

    let low = min.unwrap_or_else(|| content.min(target));
    let high = max.unwrap_or_else(|| content.max(low));
    let length = low.max(target.min(high));

    // A maximum is a limit, also for content that is larger: the bound taken from the content
    // is not allowed to go over it. A minimum above the maximum still wins.
    match (min, max) {
        (None, Some(max)) => length.min(max),
        _ => length,
    }
}

#[derive(PartialEq)]
struct FlexibleFrameModifier {
    options: ResolvedFlexibleFrame,
}

impl FlexibleFrameModifier {
    fn content_proposal(&self, proposal: ProposedSize) -> ProposedSize {
        let o = &self.options;

        ProposedSize {
            width: clamp_proposal(proposal.width, o.min_width, o.ideal_width, o.max_width),
            height: clamp_proposal(proposal.height, o.min_height, o.ideal_height, o.max_height),
        }
    }
}

impl LayoutModifier for FlexibleFrameModifier {
    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let o = &self.options;
        if let Some(v) = o.min_width {
            out.property("min width", format!("{v:.0}"));
        }
        if let Some(v) = o.ideal_width {
            out.property("ideal width", format!("{v:.0}"));
        }
        if let Some(v) = o.max_width {
            out.property("max width", format!("{v:.0}"));
        }
        if let Some(v) = o.min_height {
            out.property("min height", format!("{v:.0}"));
        }
        if let Some(v) = o.ideal_height {
            out.property("ideal height", format!("{v:.0}"));
        }
        if let Some(v) = o.max_height {
            out.property("max height", format!("{v:.0}"));
        }
        out.property("alignment", format!("{:?}", o.alignment));
    }

    fn same_as(&self, other: &dyn std::any::Any) -> bool {
        crate::view::same_value(self, other)
    }

    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
    ) -> Size {
        let o = &self.options;
        let size = content.size_that_fits(layout, self.content_proposal(proposal));

        Size::new(
            resolve_length(
                proposal.width,
                o.min_width,
                o.ideal_width,
                o.max_width,
                size.width,
            ),
            resolve_length(
                proposal.height,
                o.min_height,
                o.ideal_height,
                o.max_height,
                size.height,
            ),
        )
    }

    fn place(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        content: LayoutChild,
    ) {
        let offer = self.content_proposal(proposal);
        let size = content.size_that_fits(layout, offer);

        content.place(
            layout,
            aligned_position(bounds, size, self.options.alignment),
            offer,
        );
    }

    fn text_baseline(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
        last: bool,
    ) -> Option<f32> {
        let offer = self.content_proposal(proposal);
        let child_size = content.size_that_fits(layout, offer);
        let own_size = self.size_that_fits(layout, proposal, content);
        let pos = aligned_position(
            Rect::new(0.0, 0.0, own_size.width, own_size.height),
            child_size,
            self.options.alignment,
        );

        content
            .text_baseline(layout, offer, last)
            .map(|y| pos.y + y)
    }
}

struct FlexibleFrameElement {
    options: ResolvedFlexibleFrame,
}

impl FlexibleFrameElement {
    fn content(layout: &Layout<'_>, id: ElementId) -> Option<LayoutChild> {
        layout.children(id).first().copied().map(LayoutChild)
    }

    fn modifier(&self) -> FlexibleFrameModifier {
        FlexibleFrameModifier {
            options: self.options,
        }
    }
}

impl ElementKind for FlexibleFrameElement {
    fn name(&self) -> &'static str {
        "FlexibleFrame"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        self.modifier().inspect(out);
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let Some(content) = Self::content(layout, id) else {
            return Size::default();
        };

        self.modifier().size_that_fits(layout, proposal, content)
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        if let Some(content) = Self::content(layout, id) {
            self.modifier().place(layout, bounds, proposal, content);
        }
    }

    fn text_baseline(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let content = Self::content(layout, id)?;

        self.modifier()
            .text_baseline(layout, proposal, content, last)
    }

    fn layout_priority(&mut self, layout: &mut Layout<'_>, id: ElementId) -> f32 {
        Self::content(layout, id).map_or(0.0, |content| content.layout_priority(layout))
    }

    fn pane_size(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
    ) -> Option<Binding<Option<f32>>> {
        Self::content(layout, id).and_then(|content| layout.pane_size(content.element()))
    }

    fn grid_cell(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
    ) -> crate::stacks::grid_view::GridCell {
        Self::content(layout, id).map_or_else(Default::default, |content| content.grid_cell(layout))
    }

    fn is_spacer(&mut self, layout: &mut Layout<'_>, id: ElementId) -> bool {
        Self::content(layout, id).is_some_and(|content| content.is_spacer(layout))
    }

    fn z_index(&mut self, layout: &mut Layout<'_>, id: ElementId) -> f32 {
        layout
            .children(id)
            .first()
            .map_or(0.0, |&content| layout.z_index(content))
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(&content) = layout.children(id).first() {
            layout.paint(content, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        layout
            .children(id)
            .first()
            .is_some_and(|&content| layout.hit_test(content, point, path))
    }
}

struct FlexibleFramed {
    content: View,
    options: FlexibleFrameOptions,
}

impl ViewNode for FlexibleFramed {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<FlexibleFramed>())
            .is_some_and(|other| {
                self.options == other.options && self.content.same_as(&other.content)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(FlexibleFrameElement {
            options: ResolvedFlexibleFrame {
                alignment: self.options.alignment,
                ..ResolvedFlexibleFrame::default()
            },
        });

        let bind_finite =
            |name: &'static str,
             prop: &Option<Prop<f32>>,
             slot: fn(&mut ResolvedFlexibleFrame) -> &mut Option<f32>| {
                context.bind_as(
                    id,
                    name,
                    option_prop(prop),
                    move |element: &mut FlexibleFrameElement, value| {
                        let clean = finite_non_negative(value);
                        let target = slot(&mut element.options);

                        if *target == clean {
                            return Change::None;
                        }

                        *target = clean;

                        Change::Layout
                    },
                );
            };

        let bind_max =
            |name: &'static str,
             prop: &Option<Prop<f32>>,
             slot: fn(&mut ResolvedFlexibleFrame) -> &mut Option<f32>| {
                context.bind_as(
                    id,
                    name,
                    option_prop(prop),
                    move |element: &mut FlexibleFrameElement, value| {
                        let clean = non_nan_non_negative(value);
                        let target = slot(&mut element.options);

                        if *target == clean {
                            return Change::None;
                        }

                        *target = clean;

                        Change::Layout
                    },
                );
            };

        bind_finite("min_width", &self.options.min_width, |o| &mut o.min_width);
        bind_finite("ideal_width", &self.options.ideal_width, |o| {
            &mut o.ideal_width
        });
        bind_max("max_width", &self.options.max_width, |o| &mut o.max_width);
        bind_finite("min_height", &self.options.min_height, |o| {
            &mut o.min_height
        });
        bind_finite("ideal_height", &self.options.ideal_height, |o| {
            &mut o.ideal_height
        });
        bind_max("max_height", &self.options.max_height, |o| {
            &mut o.max_height
        });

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
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<FlexibleFramed>())
        else {
            return false;
        };

        if self.options.alignment != old.options.alignment {
            let alignment = self.options.alignment;

            if context
                .tree()
                .update_kind::<FlexibleFrameElement>(id, |element| {
                    element.options.alignment = alignment;

                    Change::Layout
                })
                .is_none()
            {
                return false;
            }
        }

        type SlotPair<'a> = (&'static str, &'a Option<Prop<f32>>, &'a Option<Prop<f32>>);

        let mut ok = true;
        let slots: [SlotPair<'_>; 6] = [
            ("min_width", &self.options.min_width, &old.options.min_width),
            (
                "ideal_width",
                &self.options.ideal_width,
                &old.options.ideal_width,
            ),
            ("max_width", &self.options.max_width, &old.options.max_width),
            (
                "min_height",
                &self.options.min_height,
                &old.options.min_height,
            ),
            (
                "ideal_height",
                &self.options.ideal_height,
                &old.options.ideal_height,
            ),
            (
                "max_height",
                &self.options.max_height,
                &old.options.max_height,
            ),
        ];

        for (name, next, prev) in slots {
            if next != prev || next.as_ref().is_some_and(Prop::needs_environment) {
                ok &= context.rebind::<FlexibleFrameElement, Option<f32>>(
                    id,
                    name,
                    option_prop(next),
                );
            }
        }

        ok && update_only_child(&self.content, &old.content, id, context)
    }
}

/// Options for fractional sizing relative to the offered container size:
/// `.relative_frame(width: 0.5, alignment: .leading)`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RelativeFrameOptions {
    /// Fraction of the container's offered width (e.g. `0.5` for 50%).
    pub width: Option<Prop<f32>>,
    /// Fraction of the container's offered height (e.g. `0.5` for 50%).
    pub height: Option<Prop<f32>>,
    /// Alignment of the content inside the computed frame.
    pub alignment: Alignment,
}

#[crate::dot_helpers]
impl RelativeFrameOptions {
    pub fn width(mut self, fraction: impl IntoProp<f32>) -> Self {
        self.width = Some(fraction.into_prop());

        self
    }

    pub fn height(mut self, fraction: impl IntoProp<f32>) -> Self {
        self.height = Some(fraction.into_prop());

        self
    }

    pub fn alignment(mut self, alignment: impl Into<Alignment>) -> Self {
        self.alignment = alignment.into();

        self
    }
}

/// Options for dividing a container (or scroll viewport) along axes into equal columns or rows:
/// `.container_relative_frame(.horizontal, count: 3, span: 1, spacing: 12)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContainerRelativeFrameOptions {
    /// Total equal divisions across the container (at least 1).
    pub count: u32,
    /// Number of divisions this view spans (at least 1).
    pub span: u32,
    /// Gap between adjacent divisions, in points.
    pub spacing: f32,
    /// Alignment of the content inside the computed frame.
    pub alignment: Alignment,
}

impl Default for ContainerRelativeFrameOptions {
    fn default() -> Self {
        Self {
            count: 1,
            span: 1,
            spacing: 0.0,
            alignment: Alignment::CENTER,
        }
    }
}

#[crate::dot_helpers]
impl ContainerRelativeFrameOptions {
    pub fn count(mut self, count: u32) -> Self {
        self.count = count;

        self
    }

    pub fn span(mut self, span: u32) -> Self {
        self.span = span;

        self
    }

    pub fn spacing(mut self, spacing: impl Number) -> Self {
        self.spacing = spacing.to_f32();

        self
    }

    pub fn alignment(mut self, alignment: impl Into<Alignment>) -> Self {
        self.alignment = alignment.into();

        self
    }
}

/// Container length available on one axis: finite proposal if offered, else the enclosing scroll
/// view's viewport dimension when that axis is unconstrained.
fn container_axis_length(
    proposed: Option<f32>,
    scroll_info: Option<&Rc<dyn ScrollInfo>>,
    axis: Axis,
) -> Option<f32> {
    if let Some(length) = proposed.filter(|v| !v.is_nan()) {
        return Some(length.max(0.0));
    }

    let viewport = scroll_info?.visible_rect();
    let len = match axis {
        Axis::Horizontal => viewport.width,
        Axis::Vertical => viewport.height,
    };

    (len.is_finite() && len > 0.0).then_some(len)
}

fn scaled_axis_length(
    proposed: Option<f32>,
    fraction: Option<f32>,
    scroll_info: Option<&Rc<dyn ScrollInfo>>,
    axis: Axis,
) -> Option<f32> {
    let fraction = finite_non_negative(fraction)?;
    let base = container_axis_length(proposed, scroll_info, axis)?;

    if base.is_infinite() {
        return Some(if fraction == 0.0 { 0.0 } else { f32::INFINITY });
    }

    Some((base * fraction).max(0.0))
}

fn divided_axis_length(
    proposed: Option<f32>,
    options: ContainerRelativeFrameOptions,
    scroll_info: Option<&Rc<dyn ScrollInfo>>,
    axis: Axis,
) -> Option<f32> {
    let base = container_axis_length(proposed, scroll_info, axis)?;

    if base.is_infinite() {
        return Some(f32::INFINITY);
    }

    let count = options.count.max(1) as f32;
    let span = options.span.max(1) as f32;
    let spacing = if options.spacing.is_finite() {
        options.spacing.max(0.0)
    } else {
        0.0
    };
    let gaps = (count - 1.0) * spacing;
    let unit = ((base - gaps) / count).max(0.0);

    Some((unit * span + (span - 1.0) * spacing).max(0.0))
}

enum RelativeMode {
    Fraction {
        width: Option<f32>,
        height: Option<f32>,
    },
    Divided {
        axes: LayoutAxes,
        options: ContainerRelativeFrameOptions,
    },
}

struct RelativeFrameElement {
    mode: RelativeMode,
    alignment: Alignment,
    scroll_info: Option<Rc<dyn ScrollInfo>>,
    watched_id: Option<ElementId>,
}

impl Drop for RelativeFrameElement {
    fn drop(&mut self) {
        if let (Some(info), Some(id)) = (&self.scroll_info, self.watched_id) {
            info.unwatch(id);
        }
    }
}

impl RelativeFrameElement {
    fn content(layout: &Layout<'_>, id: ElementId) -> Option<LayoutChild> {
        layout.children(id).first().copied().map(LayoutChild)
    }

    fn resolved_dims(&self, proposal: ProposedSize) -> (Option<f32>, Option<f32>) {
        let info = self.scroll_info.as_ref();

        match self.mode {
            RelativeMode::Fraction { width, height } => (
                scaled_axis_length(proposal.width, width, info, Axis::Horizontal),
                scaled_axis_length(proposal.height, height, info, Axis::Vertical),
            ),
            RelativeMode::Divided { axes, options } => (
                axes.contains_horizontal()
                    .then(|| divided_axis_length(proposal.width, options, info, Axis::Horizontal))
                    .flatten(),
                axes.contains_vertical()
                    .then(|| divided_axis_length(proposal.height, options, info, Axis::Vertical))
                    .flatten(),
            ),
        }
    }

    fn content_proposal(&self, proposal: ProposedSize) -> ProposedSize {
        let (width, height) = self.resolved_dims(proposal);

        ProposedSize {
            width: width.or(proposal.width),
            height: height.or(proposal.height),
        }
    }
}

impl ElementKind for RelativeFrameElement {
    fn name(&self) -> &'static str {
        match self.mode {
            RelativeMode::Fraction { .. } => "RelativeFrame",
            RelativeMode::Divided { .. } => "ContainerRelativeFrame",
        }
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        match self.mode {
            RelativeMode::Fraction { width, height } => {
                if let Some(w) = width {
                    out.property("width fraction", format!("{w:.2}"));
                }
                if let Some(h) = height {
                    out.property("height fraction", format!("{h:.2}"));
                }
            }
            RelativeMode::Divided { axes, options } => {
                out.property("axes", format!("{axes:?}"));
                out.property("count", options.count);
                out.property("span", options.span);
                out.property("spacing", format!("{:.0}", options.spacing));
            }
        }
        out.property("alignment", format!("{:?}", self.alignment));
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let Some(content) = Self::content(layout, id) else {
            return Size::default();
        };
        let (width, height) = self.resolved_dims(proposal);
        let offer = ProposedSize {
            width: width.or(proposal.width),
            height: height.or(proposal.height),
        };
        let size = content.size_that_fits(layout, offer);

        Size::new(width.unwrap_or(size.width), height.unwrap_or(size.height))
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        if let Some(content) = Self::content(layout, id) {
            let offer = self.content_proposal(proposal);
            let size = content.size_that_fits(layout, offer);

            content.place(
                layout,
                aligned_position(bounds, size, self.alignment),
                offer,
            );
        }
    }

    fn text_baseline(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let content = Self::content(layout, id)?;
        let (width, height) = self.resolved_dims(proposal);
        let offer = ProposedSize {
            width: width.or(proposal.width),
            height: height.or(proposal.height),
        };
        let child_size = content.size_that_fits(layout, offer);
        let own_size = Size::new(
            width.unwrap_or(child_size.width),
            height.unwrap_or(child_size.height),
        );
        let pos = aligned_position(
            Rect::new(0.0, 0.0, own_size.width, own_size.height),
            child_size,
            self.alignment,
        );

        content
            .text_baseline(layout, offer, last)
            .map(|y| pos.y + y)
    }

    fn layout_priority(&mut self, layout: &mut Layout<'_>, id: ElementId) -> f32 {
        Self::content(layout, id).map_or(0.0, |content| content.layout_priority(layout))
    }

    fn pane_size(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
    ) -> Option<Binding<Option<f32>>> {
        Self::content(layout, id).and_then(|content| layout.pane_size(content.element()))
    }

    fn grid_cell(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
    ) -> crate::stacks::grid_view::GridCell {
        Self::content(layout, id).map_or_else(Default::default, |content| content.grid_cell(layout))
    }

    fn is_spacer(&mut self, layout: &mut Layout<'_>, id: ElementId) -> bool {
        Self::content(layout, id).is_some_and(|content| content.is_spacer(layout))
    }

    fn z_index(&mut self, layout: &mut Layout<'_>, id: ElementId) -> f32 {
        layout
            .children(id)
            .first()
            .map_or(0.0, |&content| layout.z_index(content))
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(&content) = layout.children(id).first() {
            layout.paint(content, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        layout
            .children(id)
            .first()
            .is_some_and(|&content| layout.hit_test(content, point, path))
    }
}

struct RelativeFramed {
    content: View,
    options: RelativeFrameOptions,
}

impl ViewNode for RelativeFramed {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<RelativeFramed>())
            .is_some_and(|other| {
                self.options == other.options && self.content.same_as(&other.content)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let scroll_info = untrack(|| context.environment().get::<ScrollInfoKey>());
        let id = context.tree().insert(RelativeFrameElement {
            mode: RelativeMode::Fraction {
                width: None,
                height: None,
            },
            alignment: self.options.alignment,
            scroll_info: scroll_info.clone(),
            watched_id: None,
        });

        if let Some(info) = &scroll_info {
            info.watch(id);
            context
                .tree()
                .with_kind_mut(id, |element: &mut RelativeFrameElement| {
                    element.watched_id = Some(id);
                });
        }

        context.bind_as(
            id,
            "width",
            option_prop(&self.options.width),
            |element: &mut RelativeFrameElement, value| {
                let clean = finite_non_negative(value);

                if let RelativeMode::Fraction { width, .. } = &mut element.mode {
                    if *width == clean {
                        return Change::None;
                    }

                    *width = clean;

                    return Change::Layout;
                }

                Change::None
            },
        );
        context.bind_as(
            id,
            "height",
            option_prop(&self.options.height),
            |element: &mut RelativeFrameElement, value| {
                let clean = finite_non_negative(value);

                if let RelativeMode::Fraction { height, .. } = &mut element.mode {
                    if *height == clean {
                        return Change::None;
                    }

                    *height = clean;

                    return Change::Layout;
                }

                Change::None
            },
        );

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
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<RelativeFramed>())
        else {
            return false;
        };

        if self.options.alignment != old.options.alignment {
            let alignment = self.options.alignment;

            if context
                .tree()
                .update_kind::<RelativeFrameElement>(id, |element| {
                    element.alignment = alignment;

                    Change::Layout
                })
                .is_none()
            {
                return false;
            }
        }

        let mut ok = true;

        if self.options.width != old.options.width
            || self
                .options
                .width
                .as_ref()
                .is_some_and(Prop::needs_environment)
        {
            ok &= context.rebind::<RelativeFrameElement, Option<f32>>(
                id,
                "width",
                option_prop(&self.options.width),
            );
        }

        if self.options.height != old.options.height
            || self
                .options
                .height
                .as_ref()
                .is_some_and(Prop::needs_environment)
        {
            ok &= context.rebind::<RelativeFrameElement, Option<f32>>(
                id,
                "height",
                option_prop(&self.options.height),
            );
        }

        ok && update_only_child(&self.content, &old.content, id, context)
    }
}

struct ContainerRelativeFramed {
    content: View,
    axes: LayoutAxes,
    options: ContainerRelativeFrameOptions,
}

impl ViewNode for ContainerRelativeFramed {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<ContainerRelativeFramed>())
            .is_some_and(|other| {
                self.axes == other.axes
                    && self.options == other.options
                    && self.content.same_as(&other.content)
            })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let scroll_info = untrack(|| context.environment().get::<ScrollInfoKey>());
        let id = context.tree().insert(RelativeFrameElement {
            mode: RelativeMode::Divided {
                axes: self.axes,
                options: self.options,
            },
            alignment: self.options.alignment,
            scroll_info: scroll_info.clone(),
            watched_id: None,
        });

        if let Some(info) = &scroll_info {
            info.watch(id);
            context
                .tree()
                .with_kind_mut(id, |element: &mut RelativeFrameElement| {
                    element.watched_id = Some(id);
                });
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
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<ContainerRelativeFramed>())
        else {
            return false;
        };

        if self.axes != old.axes || self.options != old.options {
            let axes = self.axes;
            let options = self.options;

            if context
                .tree()
                .update_kind::<RelativeFrameElement>(id, |element| {
                    element.mode = RelativeMode::Divided { axes, options };
                    element.alignment = options.alignment;

                    Change::Layout
                })
                .is_none()
            {
                return false;
            }
        }

        update_only_child(&self.content, &old.content, id, context)
    }
}

/// Offers nothing on the axes it fixes, so the content takes its ideal size there.
#[derive(PartialEq)]
struct FixedSizeModifier {
    horizontal: bool,
    vertical: bool,
}

impl FixedSizeModifier {
    fn content_proposal(&self, proposal: ProposedSize) -> ProposedSize {
        ProposedSize {
            width: if self.horizontal {
                None
            } else {
                proposal.width
            },
            height: if self.vertical { None } else { proposal.height },
        }
    }
}

impl LayoutModifier for FixedSizeModifier {
    fn same_as(&self, other: &dyn std::any::Any) -> bool {
        crate::view::same_value(self, other)
    }

    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
    ) -> Size {
        content.size_that_fits(layout, self.content_proposal(proposal))
    }

    fn place(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        content: LayoutChild,
    ) {
        content.place(
            layout,
            Point::new(bounds.x, bounds.y),
            self.content_proposal(proposal),
        );
    }

    fn text_baseline(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
        last: bool,
    ) -> Option<f32> {
        content.text_baseline(layout, self.content_proposal(proposal), last)
    }
}

/// How the padding of a view is made of its sides, for `.padding(top: 8, horizontal: 12)`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PaddingOptions {
    pub insets: EdgeInsets,
}

#[crate::dot_helpers]
impl PaddingOptions {
    pub fn top(mut self, length: impl Number) -> Self {
        self.insets.top = length.to_f32();

        self
    }

    pub fn leading(mut self, length: impl Number) -> Self {
        self.insets.leading = length.to_f32();

        self
    }

    pub fn bottom(mut self, length: impl Number) -> Self {
        self.insets.bottom = length.to_f32();

        self
    }

    pub fn trailing(mut self, length: impl Number) -> Self {
        self.insets.trailing = length.to_f32();

        self
    }

    /// Leading and trailing.
    pub fn horizontal(mut self, length: impl Number) -> Self {
        let length = length.to_f32();

        self.insets.leading = length;
        self.insets.trailing = length;

        self
    }

    /// Top and bottom.
    pub fn vertical(mut self, length: impl Number) -> Self {
        let length = length.to_f32();

        self.insets.top = length;
        self.insets.bottom = length;

        self
    }

    /// Every side.
    pub fn all(mut self, length: impl Number) -> Self {
        self.insets = EdgeInsets::all(length.to_f32());

        self
    }
}

/// An aspect ratio and what fills the space with it: with no ratio, that of the view's ideal size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AspectRatioOptions {
    pub ratio: Option<f32>,
    pub mode: ContentMode,
}

impl Default for AspectRatioOptions {
    fn default() -> Self {
        Self {
            ratio: None,
            mode: ContentMode::Fit,
        }
    }
}

#[crate::dot_helpers]
impl AspectRatioOptions {
    /// Width divided by height.
    pub fn ratio(mut self, ratio: impl Number) -> Self {
        self.ratio = Some(ratio.to_f32());

        self
    }

    pub fn mode(mut self, mode: impl Into<ContentMode>) -> Self {
        self.mode = mode.into();

        self
    }
}

/// Whether content at an aspect ratio fits inside what it is offered or covers it, which is also
/// how pictures and video are drawn in their frames: one type for both.
pub use elg_render::display::ContentMode;

/// Offers the content a size at an aspect ratio.
#[derive(PartialEq)]
struct AspectRatioModifier {
    /// Width divided by height; unset: that of the content's ideal size.
    ratio: Option<f32>,
    mode: ContentMode,
}

impl AspectRatioModifier {
    fn content_proposal(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
    ) -> ProposedSize {
        let mut ratio = self
            .ratio
            .filter(|r| r.is_finite() && *r > 0.0)
            .unwrap_or(0.0);

        if ratio <= 0.0 {
            let ideal = content.size_that_fits(layout, ProposedSize::unspecified());

            if !(ideal.width > 0.0
                && ideal.height > 0.0
                && ideal.width.is_finite()
                && ideal.height.is_finite())
            {
                // No shape to keep.
                return proposal;
            }

            ratio = ideal.width / ideal.height;
        }

        if !ratio.is_finite() || ratio <= 0.0 {
            return proposal;
        }

        let finite = |length: Option<f32>| length.filter(|length| length.is_finite());

        match (finite(proposal.width), finite(proposal.height)) {
            (Some(width), Some(height)) => {
                let width = match self.mode {
                    ContentMode::Fit => width.min(height * ratio),
                    ContentMode::Fill => width.max(height * ratio),
                };

                ProposedSize {
                    width: Some(width),
                    height: Some(width / ratio),
                }
            }
            (Some(width), None) => ProposedSize {
                width: Some(width),
                height: Some(width / ratio),
            },
            (None, Some(height)) => ProposedSize {
                width: Some(height * ratio),
                height: Some(height),
            },
            (None, None) => {
                // Nothing to fit into: the content's ideal width, at the ratio.
                let ideal = content.size_that_fits(layout, ProposedSize::unspecified());

                ProposedSize {
                    width: Some(ideal.width),
                    height: Some(ideal.width / ratio),
                }
            }
        }
    }
}

impl LayoutModifier for AspectRatioModifier {
    fn same_as(&self, other: &dyn std::any::Any) -> bool {
        crate::view::same_value(self, other)
    }

    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
    ) -> Size {
        let offer = self.content_proposal(layout, proposal, content);

        content.size_that_fits(layout, offer)
    }

    fn place(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        content: LayoutChild,
    ) {
        let offer = self.content_proposal(layout, proposal, content);

        content.place(layout, Point::new(bounds.x, bounds.y), offer);
    }

    fn text_baseline(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
        last: bool,
    ) -> Option<f32> {
        let offer = self.content_proposal(layout, proposal, content);

        content.text_baseline(layout, offer, last)
    }
}

/// Gives the view a layout priority, and lays it out as it is.
#[derive(PartialEq)]
struct LayoutPriorityModifier {
    priority: f32,
}

impl LayoutModifier for LayoutPriorityModifier {
    fn same_as(&self, other: &dyn std::any::Any) -> bool {
        crate::view::same_value(self, other)
    }

    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
    ) -> Size {
        content.size_that_fits(layout, proposal)
    }

    fn place(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        content: LayoutChild,
    ) {
        content.place(layout, Point::new(bounds.x, bounds.y), proposal);
    }

    fn layout_priority(&self) -> Option<f32> {
        Some(self.priority)
    }
}

/// The modifiers every view has.
#[crate::dot_helpers]
pub trait ViewExt: IntoView + Sized {
    /// A modifier of your own that takes part in layout.
    fn layout_modifier(self, modifier: impl LayoutModifier) -> View {
        let modifier = Rc::new(modifier);

        View::new(Modified {
            content: self.into_view(),
            modifier: modifier.clone(),
            any: modifier,
        })
    }

    /// Space of `length` on every side.
    fn padding(self, length: impl IntoProp<f32>) -> View {
        self.padding_edges(Edges::ALL, length)
    }

    /// Space of `length` on the given edges.
    fn padding_edges(self, edges: impl Into<Edges>, length: impl IntoProp<f32>) -> View {
        let edges = edges.into();

        let length = length.into_prop();

        let insets = move |length: f32| {
            let on = |edge: Edges| if edges.contains(edge) { length } else { 0.0 };

            EdgeInsets {
                top: on(Edges::TOP),
                leading: on(Edges::LEADING),
                bottom: on(Edges::BOTTOM),
                trailing: on(Edges::TRAILING),
            }
        };

        let insets = match length.static_value() {
            Some(length) => Prop::Value(insets(*length)),
            None => Prop::from_environment(move |environment| insets(length.get(environment))),
        };

        self.padding_insets(insets)
    }

    /// Space on the sides that `options` sets.
    fn padding_with(self, options: impl FnOnce(PaddingOptions) -> PaddingOptions) -> View {
        self.padding_insets(options(PaddingOptions::default()).insets)
    }

    /// Space of the given size on each edge.
    fn padding_insets(self, insets: impl IntoProp<EdgeInsets>) -> View {
        View::new(Padded {
            content: self.into_view(),
            insets: insets.into_prop(),
        })
    }

    /// A frame of fixed (or reactive) dimensions, with the content aligned in it.
    fn frame(self, width: impl IntoProp<f32>, height: impl IntoProp<f32>) -> View {
        self.frame_with(|options| options.width(width).height(height))
    }

    /// A frame of one fixed size that follows state, like [`frame`](ViewExt::frame) but laid out
    /// again whenever the size changes: a panel or a window that is resized by dragging. The content
    /// is offered that size and sits in the frame at `alignment`. A size that is not finite or is
    /// negative is taken as 0.
    fn frame_size(self, size: impl IntoProp<Size>, alignment: impl Into<Alignment>) -> View {
        let alignment = alignment.into();

        View::new(SizedFrame {
            content: self.into_view(),
            size: size.into_prop(),
            alignment,
        })
    }

    /// A frame with `options`.
    fn frame_with(self, options: impl FnOnce(FrameOptions) -> FrameOptions) -> View {
        let options = options(FrameOptions::default());

        if options.is_flexible() {
            return self.frame_flexible(options.flexible());
        }

        View::new(Framed {
            content: self.into_view(),
            width: options.width,
            height: options.height,
            alignment: options.alignment,
        })
    }

    /// Stacks give views of higher priority room first.
    fn layout_priority(self, priority: impl Number) -> View {
        let priority = priority.to_f32();
        self.layout_modifier(LayoutPriorityModifier { priority })
    }

    /// Hands the view so far to `modifier`, and goes on from what it returns: a modifier of your
    /// own, written as a function, that can be put anywhere in a chain.
    fn apply(self, modifier: impl FnOnce(View) -> View) -> View {
        modifier(self.into_view())
    }

    /// A frame whose size is a range.
    fn frame_flexible(self, options: FlexibleFrameOptions) -> View {
        View::new(FlexibleFramed {
            content: self.into_view(),
            options,
        })
    }

    /// Sizes the view as fractions of its container's offered width and height, aligned at centre.
    fn relative_frame(self, width: impl IntoProp<f32>, height: impl IntoProp<f32>) -> View {
        self.relative_frame_with(|options| options.width(width).height(height))
    }

    /// Sizes the view relative to its container as `options` say:
    /// `.relative_frame(width: 0.5, alignment: .leading)`.
    fn relative_frame_with(
        self,
        options: impl FnOnce(RelativeFrameOptions) -> RelativeFrameOptions,
    ) -> View {
        View::new(RelativeFramed {
            content: self.into_view(),
            options: options(RelativeFrameOptions::default()),
        })
    }

    /// Sizes the view along `axes` to match its enclosing container (or scroll viewport).
    fn container_relative_frame(self, axes: impl Into<LayoutAxes>) -> View {
        self.container_relative_frame_with(axes, |options| options)
    }

    /// Sizes the view along `axes` relative to its container (or scroll viewport), divided into
    /// columns or rows by `options`:
    /// `.container_relative_frame(.horizontal, count: 3, spacing: 12)`.
    fn container_relative_frame_with(
        self,
        axes: impl Into<LayoutAxes>,
        options: impl FnOnce(ContainerRelativeFrameOptions) -> ContainerRelativeFrameOptions,
    ) -> View {
        View::new(ContainerRelativeFramed {
            content: self.into_view(),
            axes: axes.into(),
            options: options(ContainerRelativeFrameOptions::default()),
        })
    }

    /// Proposes nothing on either axis, so the view takes its ideal size.
    fn fixed_size(self) -> View {
        self.fixed_size_axes(true, true)
    }

    /// Offers nothing on the chosen axes, so the view takes its ideal size there.
    fn fixed_size_axes(self, horizontal: bool, vertical: bool) -> View {
        self.layout_modifier(FixedSizeModifier {
            horizontal,
            vertical,
        })
    }

    /// Sizes the view at an aspect ratio: width divided by height, or with `None` that of the
    /// view's ideal size.
    ///
    /// Panics with a usage error when the ratio is not positive and finite.
    fn aspect_ratio(self, ratio: impl Number, mode: impl Into<ContentMode>) -> View {
        sized_by_ratio(self.into_view(), Some(ratio.to_f32()), mode.into())
    }

    /// An aspect ratio as `options` say, where the ratio is the view's own (an image's) unless it is
    /// given: `.aspect_ratio(mode: .fill)` or `.aspect_ratio(ratio: 1.5, mode: .fill)`.
    fn aspect_ratio_with(
        self,
        options: impl FnOnce(AspectRatioOptions) -> AspectRatioOptions,
    ) -> View {
        let options = options(AspectRatioOptions::default());

        sized_by_ratio(self.into_view(), options.ratio, options.mode)
    }
}

/// `view` at `ratio`, or at the ratio of its ideal size without one.
fn sized_by_ratio(view: View, ratio: Option<f32>, mode: ContentMode) -> View {
    if let Some(ratio) = ratio
        && !(ratio > 0.0 && ratio.is_finite())
    {
        throw_usage(format!("aspect_ratio({ratio}): the ratio must be positive"));
    }

    view.layout_modifier(AspectRatioModifier { ratio, mode })
}

impl<V: IntoView> ViewExt for V {}

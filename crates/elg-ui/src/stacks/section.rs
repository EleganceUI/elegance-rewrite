//! Grouped sections with optional headers and footers, and sticky header pinning inside
//! [`ScrollView`](crate::ScrollView) and lazy stacks.

use crate::environment::prop::{IntoProp, Number, Prop};
use crate::graphics::paint::{DisplayList, translate};
use crate::layout::Layout;
use crate::layout::modifiers::LayoutChild;
use crate::scroll::{ScrollInfo, ScrollInfoKey};
use crate::stacks::{horizontal_fraction, stack_place, stack_size, vertical_fraction};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{Alignment, Axis, Point, ProposedSize, Rect, Size};
use elg_reactive::untrack;
use std::cell::RefCell;
use std::rc::Rc;

/// Shared geometry for a header that pins to the leading viewport edge of its enclosing
/// [`ScrollView`](crate::ScrollView) while its section is visible.
pub(crate) struct PinState {
    pub(crate) info: Option<Rc<dyn ScrollInfo>>,
    pub(crate) axis: Axis,
    pub(crate) pinned: bool,
    /// Leading coordinate of the header in scroll content layout space.
    pub(crate) header_origin: f32,
    /// Extent of the header along `axis`.
    pub(crate) header_size: f32,
    /// Trailing coordinate of the section along `axis` (where the next section begins).
    pub(crate) section_end: f32,
}

impl PinState {
    pub(crate) fn new(info: Option<Rc<dyn ScrollInfo>>, axis: Axis, pinned: bool) -> Self {
        Self {
            info,
            axis,
            pinned,
            header_origin: 0.0,
            header_size: 0.0,
            section_end: 0.0,
        }
    }

    /// Computes the live shift in points from the header's laid-out position to its pinned drawn
    /// position, using the enclosing scroll view's live drawn visible rectangle.
    pub(crate) fn offset(&self) -> Point {
        if !self.pinned {
            return Point::default();
        }

        let Some(info) = &self.info else {
            return Point::default();
        };
        let visible = info.drawn_visible_rect();
        let view_start = match self.axis {
            Axis::Vertical => visible.y,
            Axis::Horizontal => visible.x,
        };
        let max_pos = (self.section_end - self.header_size).max(self.header_origin);

        if !view_start.is_finite() || !self.header_origin.is_finite() || !max_pos.is_finite() {
            return Point::default();
        }

        let pinned_pos = view_start.clamp(self.header_origin, max_pos);
        let delta = pinned_pos - self.header_origin;

        match self.axis {
            Axis::Vertical => Point::new(0.0, delta),
            Axis::Horizontal => Point::new(delta, 0.0),
        }
    }
}

/// Wrapper element around a sticky header that shifts painting, hit testing, and `content_offset`
/// together so buttons, hover, focus rings, and drag areas inside pinned headers stay aligned.
pub(crate) struct PinnedHeaderElement {
    pub(crate) pin: Rc<RefCell<PinState>>,
}

impl PinnedHeaderElement {
    fn content(layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }
}

impl ElementKind for PinnedHeaderElement {
    fn name(&self) -> &'static str {
        "PinnedHeader"
    }

    fn content_offset(&self) -> Point {
        self.pin.borrow().offset()
    }

    fn wrapped_child(&self, layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        Self::content(layout, id)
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

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let Some(content) = Self::content(layout, id) else {
            return;
        };
        let shift = self.pin.borrow().offset();

        if shift.x == 0.0 && shift.y == 0.0 {
            layout.paint(content, list);

            return;
        }

        let mut inner = list.scratch();

        layout.paint(content, &mut inner);
        translate(&mut inner.commands, shift.x, shift.y);
        list.pass_rings_of(&mut inner, shift);
        list.absorb(&inner);
        list.commands.extend(inner.commands);
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        let Some(content) = Self::content(layout, id) else {
            return false;
        };
        let shift = self.pin.borrow().offset();
        let shifted = Point::new(point.x - shift.x, point.y - shift.y);

        layout.hit_test(content, shifted, path)
    }
}

/// A grouped section of views with an optional header and footer.
///
/// Inside a [`ScrollView`](crate::ScrollView), setting [`pinned_header`](Self::pinned_header) to
/// `true` pins the section's header to the leading edge of the viewport while the section is
/// visible and pushes it out cleanly when the section's trailing edge approaches.
pub struct Section {
    header: Option<View>,
    footer: Option<View>,
    content: Vec<View>,
    axis: Axis,
    spacing: Option<f32>,
    alignment: Alignment,
    pinned_header: Prop<bool>,
}

impl Default for Section {
    fn default() -> Self {
        Self::new()
    }
}

#[crate::dot_helpers]
impl Section {
    /// An empty vertical section with no header or footer.
    pub fn new() -> Self {
        Self {
            header: None,
            footer: None,
            content: Vec::new(),
            axis: Axis::Vertical,
            spacing: None,
            alignment: Alignment::CENTER,
            pinned_header: Prop::Value(false),
        }
    }

    /// A vertical section with a header and a single content view.
    pub fn with_header(header: impl IntoView, content: impl IntoView) -> Self {
        Self::new().header(header).child(content)
    }

    /// Sets the section header placed before its content.
    pub fn header(mut self, header: impl IntoView) -> Self {
        self.header = Some(header.into_view());

        self
    }

    /// Sets the section footer placed after its content.
    pub fn footer(mut self, footer: impl IntoView) -> Self {
        self.footer = Some(footer.into_view());

        self
    }

    /// Appends a child view to the section body.
    pub fn child(mut self, child: impl IntoView) -> Self {
        self.content.push(child.into_view());

        self
    }

    /// Appends multiple child views to the section body.
    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoView>) -> Self {
        self.content
            .extend(children.into_iter().map(IntoView::into_view));

        self
    }

    /// The gap between the header, content views, and footer.
    pub fn spacing(mut self, spacing: impl Number) -> Self {
        self.spacing = Some(spacing.to_f32());

        self
    }

    /// Cross-axis alignment of the section's views.
    pub fn alignment(mut self, alignment: impl Into<Alignment>) -> Self {
        self.alignment = alignment.into();

        self
    }

    /// The axis along which the section arranges its header, content, and footer.
    pub fn axis(mut self, axis: impl Into<Axis>) -> Self {
        self.axis = axis.into();

        self
    }

    /// Pins the header to the leading edge of an enclosing [`ScrollView`](crate::ScrollView)
    /// while the section is in sight.
    pub fn pinned_header(mut self, pinned: impl IntoProp<bool>) -> Self {
        self.pinned_header = pinned.into_prop();

        self
    }
}

impl IntoView for Section {
    fn into_view(self) -> View {
        View::new(self)
    }
}

struct SectionElement {
    axis: Axis,
    spacing: Option<f32>,
    alignment: Alignment,
    pinned_header: bool,
    header_id: Option<ElementId>,
    pin: Option<Rc<RefCell<PinState>>>,
}

impl SectionElement {
    fn cross_fraction(&self) -> f32 {
        match self.axis {
            Axis::Vertical => horizontal_fraction(self.alignment.horizontal),
            Axis::Horizontal => vertical_fraction(self.alignment.vertical),
        }
    }

    fn layout_children(layout: &Layout<'_>, id: ElementId) -> Vec<LayoutChild> {
        layout
            .layout_children(id)
            .into_iter()
            .map(LayoutChild::new)
            .collect()
    }

    /// Refreshes the pinned header bounds from the drawn frames of the section and its header.
    fn update_pin(&self, layout: &Layout<'_>, id: ElementId) {
        let (Some(header_id), Some(pin)) = (self.header_id, self.pin.as_ref()) else {
            return;
        };
        let section_frame = layout.frame_of(id);
        let header_frame = layout.frame_of(header_id);
        let mut state = pin.borrow_mut();

        state.axis = self.axis;
        state.pinned = self.pinned_header;

        if self.axis == Axis::Vertical {
            state.header_origin = header_frame.y;
            state.header_size = header_frame.height;
            state.section_end = section_frame.max_y();
        } else {
            state.header_origin = header_frame.x;
            state.header_size = header_frame.width;
            state.section_end = section_frame.max_x();
        }
    }
}

impl ElementKind for SectionElement {
    fn name(&self) -> &'static str {
        "Section"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.badges.stack = true;
        out.property(
            "axis",
            if self.axis == Axis::Vertical {
                "vertical"
            } else {
                "horizontal"
            },
        );

        if self.pinned_header {
            out.property("pinned header", "yes");
        }
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let children = Self::layout_children(layout, id);

        stack_size(layout, self.axis, self.spacing, proposal, &children)
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        let children = Self::layout_children(layout, id);

        stack_place(
            layout,
            self.axis,
            self.spacing,
            self.cross_fraction(),
            bounds,
            proposal,
            &children,
        );
        self.update_pin(layout, id);
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        self.update_pin(layout, id);

        let order = layout.paint_order(id);

        if let Some(header_id) = self.header_id {
            for child in &order {
                if *child != header_id {
                    layout.paint(*child, list);
                }
            }

            if order.contains(&header_id) {
                layout.paint(header_id, list);
            }
        } else {
            for child in order {
                layout.paint(child, list);
            }
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        self.update_pin(layout, id);

        let mut ordered: Vec<(f32, ElementId)> = layout
            .children_seen(id, false)
            .into_iter()
            .map(|child| (layout.z_index(child), child))
            .collect();

        ordered.sort_by(|a, b| a.0.total_cmp(&b.0));

        // The pinned header draws in front of body rows, so it receives hit testing first.
        if let Some(header_id) = self.header_id
            && ordered.iter().any(|(_, child)| *child == header_id)
            && layout.hit_test(header_id, point, path)
        {
            return true;
        }

        for (_, child) in ordered.into_iter().rev() {
            if Some(child) == self.header_id {
                continue;
            }

            if layout.hit_test(child, point, path) {
                return true;
            }
        }

        false
    }
}

impl ViewNode for Section {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let info = untrack(|| context.environment().get::<ScrollInfoKey>());
        let child_context = context.with_spacer_axis(Some(self.axis));
        let (header_id, pin) = if let Some(header) = &self.header {
            let pin = Rc::new(RefCell::new(PinState::new(info, self.axis, false)));
            let wrapper = context
                .tree()
                .insert(PinnedHeaderElement { pin: pin.clone() });

            crate::view::update::watch_owned_children(context, wrapper);

            let header_child = header.lower_owned(&child_context);

            context.tree().attach(wrapper, header_child);

            (Some(wrapper), Some(pin))
        } else {
            (None, None)
        };

        let id = context.tree().insert(SectionElement {
            axis: self.axis,
            spacing: self.spacing,
            alignment: self.alignment,
            pinned_header: false,
            header_id,
            pin,
        });

        context.bind_as(
            id,
            "pinned_header",
            self.pinned_header.clone(),
            |element: &mut SectionElement, pinned| {
                if element.pinned_header == pinned {
                    return Change::None;
                }

                element.pinned_header = pinned;

                if let Some(pin) = &element.pin {
                    pin.borrow_mut().pinned = pinned;
                }

                Change::Paint
            },
        );

        crate::view::update::watch_owned_children(context, id);

        if let Some(wrapper) = header_id {
            context.tree().attach(id, wrapper);
        }

        for child in &self.content {
            let element = child.lower_owned(&child_context);

            context.tree().attach(id, element);
        }

        if let Some(footer) = &self.footer {
            let element = footer.lower_owned(&child_context);

            context.tree().attach(id, element);
        }

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Section>()) else {
            return false;
        };

        if self.axis != old.axis
            || self.header.is_some() != old.header.is_some()
            || self.footer.is_some() != old.footer.is_some()
            || self.content.len() != old.content.len()
        {
            return false;
        }

        let children = context.tree().children(id);
        let expected_count = usize::from(self.header.is_some())
            + self.content.len()
            + usize::from(self.footer.is_some());

        if children.len() != expected_count {
            return false;
        }

        let info = untrack(|| context.environment().get::<ScrollInfoKey>());
        let updated = context
            .tree()
            .with_kind_mut(id, |element: &mut SectionElement| {
                let layout_changed = element.spacing.map(f32::to_bits)
                    != self.spacing.map(f32::to_bits)
                    || element.alignment != self.alignment;

                element.spacing = self.spacing;
                element.alignment = self.alignment;

                if let Some(pin) = &element.pin {
                    pin.borrow_mut().info = info;
                }

                (layout_changed, element.header_id)
            });

        let Some((layout_changed, header_wrapper)) = updated else {
            return false;
        };

        if layout_changed {
            context.tree().invalidate_layout(id);
        }

        if !context.rebind::<SectionElement, bool>(id, "pinned_header", self.pinned_header.clone())
        {
            return false;
        }

        let child_context = context.with_spacer_axis(Some(self.axis));
        let mut cursor = 0;

        if let (Some(new_header), Some(old_header)) = (&self.header, &old.header) {
            let Some(wrapper) = header_wrapper else {
                return false;
            };

            if !crate::view::update::update_only_child(
                new_header,
                old_header,
                wrapper,
                &child_context,
            ) {
                return false;
            }

            cursor += 1;
        }

        for (new_child, old_child) in self.content.iter().zip(&old.content) {
            new_child.update_child(old_child, id, children[cursor], &child_context);
            cursor += 1;
        }

        if let (Some(new_footer), Some(old_footer)) = (&self.footer, &old.footer) {
            new_footer.update_child(old_footer, id, children[cursor], &child_context);
        }

        true
    }
}

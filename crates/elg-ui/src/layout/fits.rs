//! Adaptive candidate selection: choosing the first child view that fits within the offered space.

use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::layout::modifiers::LayoutAxes;
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{Point, ProposedSize, Rect, Size};

/// Small tolerance in logical points so exact fits are not rejected by floating-point rounding.
const FIT_EPSILON: f32 = 1e-3;

/// Displays the first child view whose ideal size fits within the offered space along `axes`.
///
/// Candidates are evaluated in order. If none fit, the last candidate is chosen.
pub struct ViewThatFits {
    axes: LayoutAxes,
    children: Vec<View>,
}

impl Default for ViewThatFits {
    fn default() -> Self {
        Self::new()
    }
}

#[crate::dot_helpers]
impl ViewThatFits {
    /// Creates an empty `ViewThatFits` checking both horizontal and vertical axes.
    pub fn new() -> Self {
        Self {
            axes: LayoutAxes::Both,
            children: Vec::new(),
        }
    }

    /// Creates a `ViewThatFits` constrained along `axes`.
    pub fn in_axes(axes: impl Into<LayoutAxes>) -> Self {
        Self {
            axes: axes.into(),
            children: Vec::new(),
        }
    }

    /// Sets which axes are checked for fitting (`.horizontal`, `.vertical`, or `.both`).
    pub fn axes(mut self, axes: impl Into<LayoutAxes>) -> Self {
        self.axes = axes.into();

        self
    }

    /// Adds one candidate child view.
    pub fn child(mut self, child: impl IntoView) -> Self {
        self.children.push(child.into_view());

        self
    }

    /// Adds candidate child views in preference order.
    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoView>) -> Self {
        self.children
            .extend(children.into_iter().map(IntoView::into_view));

        self
    }
}

impl IntoView for ViewThatFits {
    fn into_view(self) -> View {
        View::new(self)
    }
}

struct ViewThatFitsElement {
    axes: LayoutAxes,
    chosen: Option<ElementId>,
}

impl ViewThatFitsElement {
    fn pick(
        &self,
        layout: &mut Layout<'_>,
        id: ElementId,
        proposal: ProposedSize,
    ) -> Option<ElementId> {
        let candidates = layout.layout_children(id);

        if candidates.is_empty() {
            return None;
        }

        let check_w = self.axes.contains_horizontal();
        let check_h = self.axes.contains_vertical();
        let probe = ProposedSize {
            width: if check_w { None } else { proposal.width },
            height: if check_h { None } else { proposal.height },
        };

        for &candidate in &candidates {
            let ideal = layout.size_that_fits(candidate, probe);
            let fits_w = !check_w
                || proposal
                    .width
                    .is_none_or(|avail| !avail.is_finite() || ideal.width <= avail + FIT_EPSILON);
            let fits_h = !check_h
                || proposal
                    .height
                    .is_none_or(|avail| !avail.is_finite() || ideal.height <= avail + FIT_EPSILON);

            if fits_w && fits_h {
                return Some(candidate);
            }
        }

        candidates.last().copied()
    }
}

impl ElementKind for ViewThatFitsElement {
    fn name(&self) -> &'static str {
        "ViewThatFits"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.property("axes", format!("{:?}", self.axes));
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let Some(chosen) = self.pick(layout, id, proposal) else {
            return Size::default();
        };

        layout.size_that_fits(chosen, proposal)
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        let chosen = self.pick(layout, id, proposal);

        self.chosen = chosen;

        if let Some(chosen) = chosen {
            layout.place(chosen, Point::new(bounds.x, bounds.y), proposal);
        }
    }

    fn text_baseline(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let chosen = self.pick(layout, id, proposal)?;

        layout.text_baseline(chosen, proposal, last)
    }

    fn z_index(&mut self, layout: &mut Layout<'_>, _id: ElementId) -> f32 {
        self.chosen.map_or(0.0, |child| layout.z_index(child))
    }

    fn active_children(&self, _children: &[ElementId]) -> Vec<ElementId> {
        self.chosen.into_iter().collect()
    }

    fn paint(&mut self, layout: &mut Layout<'_>, _id: ElementId, list: &mut DisplayList) {
        if let Some(chosen) = self.chosen
            && layout.contains(chosen)
        {
            layout.paint(chosen, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        _id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        self.chosen
            .is_some_and(|chosen| layout.contains(chosen) && layout.hit_test(chosen, point, path))
    }
}

impl ViewNode for ViewThatFits {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        let Some(other) = other
            .as_any()
            .and_then(|other| other.downcast_ref::<ViewThatFits>())
        else {
            return false;
        };

        self.axes == other.axes
            && self.children.len() == other.children.len()
            && self
                .children
                .iter()
                .zip(&other.children)
                .all(|(a, b)| a.same_as(b))
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(ViewThatFitsElement {
            axes: self.axes,
            chosen: None,
        });

        crate::view::update::watch_owned_children(context, id);

        for child in &self.children {
            let child = child.lower_owned(context);

            context.tree().attach(id, child);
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
        let Some(old) = old
            .as_any()
            .and_then(|other| other.downcast_ref::<ViewThatFits>())
        else {
            return false;
        };

        let elements = context.tree().children(id);

        if self.children.len() != old.children.len() || elements.len() != self.children.len() {
            return false;
        }

        if self.axes != old.axes {
            let axes = self.axes;

            context
                .tree()
                .update_kind::<ViewThatFitsElement>(id, |element| {
                    element.axes = axes;

                    Change::Layout
                });
        }

        for ((child, old_child), element) in self.children.iter().zip(&old.children).zip(elements) {
            child.update_child(old_child, id, element, context);
        }

        true
    }
}

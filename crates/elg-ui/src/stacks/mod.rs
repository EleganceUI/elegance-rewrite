//! Stacks, which line children up along an axis or on top of each other, and spacers.

pub(crate) mod flow;
pub(crate) mod grid;
pub(crate) mod grid_view;
pub(crate) mod lazy;

use crate::environment::prop::Number;
use crate::layout::container::{ContainerLayout, container};
use crate::layout::modifiers::LayoutChild;
use crate::layout::{DEFAULT_STACK_SPACING, Layout, aligned_position, aligned_position_in};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{
    Alignment, Axis, HorizontalAlignment, LayoutDirection, Point, ProposedSize, Rect, Size,
    VerticalAlignment,
};

fn main_of(size: Size, axis: Axis) -> f32 {
    match axis {
        Axis::Horizontal => size.width,
        Axis::Vertical => size.height,
    }
}

fn cross_of(size: Size, axis: Axis) -> f32 {
    match axis {
        Axis::Horizontal => size.height,
        Axis::Vertical => size.width,
    }
}

fn main_proposed(proposal: ProposedSize, axis: Axis) -> Option<f32> {
    match axis {
        Axis::Horizontal => proposal.width,
        Axis::Vertical => proposal.height,
    }
}

fn cross_proposed(proposal: ProposedSize, axis: Axis) -> Option<f32> {
    match axis {
        Axis::Horizontal => proposal.height,
        Axis::Vertical => proposal.width,
    }
}

fn make_proposal(axis: Axis, main: Option<f32>, cross: Option<f32>) -> ProposedSize {
    match axis {
        Axis::Horizontal => ProposedSize {
            width: main,
            height: cross,
        },
        Axis::Vertical => ProposedSize {
            width: cross,
            height: main,
        },
    }
}

/// The gaps between consecutive children. The default spacing is left out next to a spacer.
fn gaps(layout: &mut Layout<'_>, children: &[LayoutChild], spacing: Option<f32>) -> Vec<f32> {
    let spacing = spacing.map(|s| if s.is_finite() { s } else { 0.0 });
    let mut result = Vec::new();

    for pair in children.windows(2) {
        let next_to_spacer = pair[0].is_spacer(layout) || pair[1].is_spacer(layout);
        let default = if next_to_spacer {
            0.0
        } else {
            DEFAULT_STACK_SPACING
        };

        result.push(spacing.unwrap_or(default));
    }

    result
}

/// What a child is when the main axis is shared out.
struct Candidate {
    index: usize,
    priority: f32,
    spacer: bool,
    min: f32,
    flexibility: f32,
}

/// Splits the main axis among the children: higher priorities first; within a priority, other
/// children before spacers, then the least flexible first (the smallest range between the least
/// and the most they take), each offered an equal share of what is left. What the lower priorities
/// need at least is kept for them.
///
/// Returns each child's measured [`Size`] paired with the [`ProposedSize`] that produced it so
/// callers can size and place children directly without an extra re-probe pass.
fn distribute(
    layout: &mut Layout<'_>,
    axis: Axis,
    proposal: ProposedSize,
    children: &[LayoutChild],
    total_gap: f32,
) -> Vec<(Size, ProposedSize)> {
    let cross = cross_proposed(proposal, axis);
    let mut results = vec![(Size::default(), ProposedSize::default()); children.len()];

    let Some(main) = main_proposed(proposal, axis) else {
        let offer = make_proposal(axis, None, cross);
        for (slot, child) in results.iter_mut().zip(children) {
            let ideal = child.size_that_fits(layout, offer);

            *slot = (ideal, offer);
        }

        return results;
    };

    let main = if main.is_nan() { 0.0 } else { main };

    // A single child gets the entire proposed main axis directly without min/max flexibility probes.
    if children.len() == 1 {
        let offer = make_proposal(axis, Some(main.max(0.0)), cross);
        let size = children[0].size_that_fits(layout, offer);
        results[0] = (size, offer);
        return results;
    }

    let unbounded = main.is_infinite() && main.is_sign_positive();
    let total_gap = if total_gap.is_finite() {
        total_gap
    } else {
        0.0
    };
    let mut candidates = Vec::with_capacity(children.len());
    let mut reserved = 0.0;

    for (index, child) in children.iter().enumerate() {
        let min = main_of(
            child.size_that_fits(layout, make_proposal(axis, Some(0.0), cross)),
            axis,
        );
        let max = main_of(
            child.size_that_fits(layout, make_proposal(axis, Some(f32::INFINITY), cross)),
            axis,
        );
        let flexibility = max - min;

        candidates.push(Candidate {
            index,
            priority: child.layout_priority(layout),
            spacer: child.is_spacer(layout),
            min,
            // A child that takes an unlimited amount at both ends has no range to speak of.
            flexibility: if flexibility.is_nan() {
                f32::INFINITY
            } else {
                flexibility
            },
        });
        reserved += min;
    }

    // Within a priority spacers go last: they only take what the content leaves, so a row of text
    // and a spacer shows the text in full when it fits.
    candidates.sort_by(|a, b| {
        b.priority
            .total_cmp(&a.priority)
            .then(a.spacer.cmp(&b.spacer))
            .then(a.flexibility.total_cmp(&b.flexibility))
    });

    let mut remaining = main - total_gap - reserved;
    let mut group = 0;

    while group < candidates.len() {
        let mut end = group;
        let mut content_left = 0_usize;
        let mut spacers_left = 0_usize;
        // The spacers' own minimums are kept out of the content's shares.
        let mut spacer_reserve = 0.0;

        while end < candidates.len() && candidates[end].priority == candidates[group].priority {
            // What this group reserved is now up for grabs.
            remaining += candidates[end].min;

            if candidates[end].spacer {
                spacers_left += 1;
                spacer_reserve += candidates[end].min;
            } else {
                content_left += 1;
            }

            end += 1;
        }

        for candidate in &candidates[group..end] {
            let share = if candidate.spacer {
                let share = remaining / spacers_left as f32;

                spacers_left -= 1;
                spacer_reserve -= candidate.min;

                share
            } else {
                let share = (remaining - spacer_reserve) / content_left as f32;

                content_left -= 1;

                share
            };

            let offer = make_proposal(
                axis,
                Some(if share.is_nan() { 0.0 } else { share.max(0.0) }),
                cross,
            );
            let measured = children[candidate.index].size_that_fits(layout, offer);
            let raw_size = main_of(measured, axis);
            let size = if raw_size.is_nan() { 0.0 } else { raw_size };

            results[candidate.index] = (measured, offer);
            remaining -= size;

            // Only restore infinity when the stack proposal itself was unbounded (+inf - +inf = NaN);
            // finite proposals must never escalate NaN to infinity.
            if remaining.is_nan() {
                remaining = if unbounded { f32::INFINITY } else { 0.0 };
            }
        }

        group = end;
    }

    results
}

fn stack_size(
    layout: &mut Layout<'_>,
    axis: Axis,
    spacing: Option<f32>,
    proposal: ProposedSize,
    children: &[LayoutChild],
) -> Size {
    if children.is_empty() {
        return Size::default();
    }

    let gap = gaps(layout, children, spacing);
    let total_gap: f32 = gap.iter().sum();
    let distributed = distribute(layout, axis, proposal, children, total_gap);

    let mut main = total_gap;
    let mut cross = 0.0_f32;

    for (size, _) in distributed {
        main += main_of(size, axis);
        cross = cross.max(cross_of(size, axis));
    }

    match axis {
        Axis::Horizontal => Size::new(main, cross),
        Axis::Vertical => Size::new(cross, main),
    }
}

fn stack_place(
    layout: &mut Layout<'_>,
    axis: Axis,
    spacing: Option<f32>,
    cross_fraction: f32,
    bounds: Rect,
    proposal: ProposedSize,
    children: &[LayoutChild],
) {
    if children.is_empty() {
        return;
    }

    let gap = gaps(layout, children, spacing);
    let total_gap: f32 = gap.iter().sum();
    let distributed = distribute(layout, axis, proposal, children, total_gap);

    let horizontal = axis == Axis::Horizontal;
    let rtl = horizontal && layout.layout_direction().is_rtl();
    let cross_origin = if horizontal { bounds.y } else { bounds.x };
    let cross_extent = if horizontal {
        bounds.height
    } else {
        bounds.width
    };
    let mut cursor = if rtl {
        bounds.max_x()
    } else if horizontal {
        bounds.x
    } else {
        bounds.y
    };

    for (i, (child, (size, offer))) in children.iter().zip(distributed).enumerate() {
        let cross = cross_origin + (cross_extent - cross_of(size, axis)) * cross_fraction;
        let main_len = main_of(size, axis);
        let position = if rtl {
            cursor -= main_len;
            Point::new(cursor, cross)
        } else if horizontal {
            Point::new(cursor, cross)
        } else {
            Point::new(cross, cursor)
        };

        child.place(layout, position, offer);

        let step = gap.get(i).copied().unwrap_or(0.0);
        if rtl {
            cursor -= step;
        } else {
            cursor += main_len + step;
        }
    }
}

fn horizontal_fraction(alignment: HorizontalAlignment) -> f32 {
    alignment.fraction_in(LayoutDirection::LeftToRight)
}

fn vertical_fraction(alignment: VerticalAlignment) -> f32 {
    match alignment {
        VerticalAlignment::Top => 0.0,
        VerticalAlignment::Center => 0.5,
        VerticalAlignment::Bottom
        | VerticalAlignment::FirstTextBaseline
        | VerticalAlignment::LastTextBaseline => 1.0,
    }
}

fn baseline_mode(alignment: VerticalAlignment) -> Option<bool> {
    match alignment {
        VerticalAlignment::FirstTextBaseline => Some(false),
        VerticalAlignment::LastTextBaseline => Some(true),
        _ => None,
    }
}

/// Measurements for an `HStack` aligned on a shared text baseline.
struct BaselineLayout {
    total_width: f32,
    total_height: f32,
    shared_baseline: f32,
    has_text_baseline: bool,
    child_baselines: Vec<f32>,
    distributed: Vec<(Size, ProposedSize)>,
    gaps: Vec<f32>,
}

fn measure_hstack_baseline(
    layout: &mut Layout<'_>,
    spacing: Option<f32>,
    proposal: ProposedSize,
    children: &[LayoutChild],
    last: bool,
) -> BaselineLayout {
    let gap = gaps(layout, children, spacing);
    let total_gap: f32 = gap.iter().sum();
    let distributed = distribute(layout, Axis::Horizontal, proposal, children, total_gap);

    let mut total_width = total_gap;
    let mut min_top = f32::INFINITY;
    let mut max_bottom = f32::NEG_INFINITY;
    let mut has_text_baseline = false;
    let mut child_baselines = Vec::with_capacity(children.len());

    for (child, &(size, offer)) in children.iter().zip(&distributed) {
        total_width += size.width;
        let baseline = match child.text_baseline(layout, offer, last) {
            Some(b) => {
                has_text_baseline = true;
                b
            }
            None => size.height,
        };
        child_baselines.push(baseline);
        min_top = min_top.min(-baseline);
        max_bottom = max_bottom.max(size.height - baseline);
    }

    let (total_height, shared_baseline) = if min_top.is_finite() && max_bottom.is_finite() {
        ((max_bottom - min_top).max(0.0), -min_top)
    } else {
        (0.0, 0.0)
    };

    BaselineLayout {
        total_width,
        total_height,
        shared_baseline,
        has_text_baseline,
        child_baselines,
        distributed,
        gaps: gap,
    }
}

/// The layout of a vertical stack: children top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VStackLayout {
    /// Where narrower children go across the stack.
    pub alignment: HorizontalAlignment,
    /// The gap between children; unset: the default, and none next to a spacer.
    pub spacing: Option<f32>,
}

impl ContainerLayout for VStackLayout {
    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let spacing = self.spacing.unwrap_or(DEFAULT_STACK_SPACING);
        out.badges.stack = true;
        out.metrics.guide = Some(crate::accessibility::inspect::LayoutGuideKind::Stack {
            axis: Axis::Vertical,
            spacing,
        });
        out.property("axis", "vertical");
        out.property("spacing", format!("{spacing:.1}"));
        out.property("alignment", format!("{:?}", self.alignment));
    }

    fn same_as(&self, other: &dyn std::any::Any) -> bool {
        crate::view::same_value(self, other)
    }

    fn has_rows(&self) -> bool {
        true
    }

    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        children: &[LayoutChild],
    ) -> Size {
        stack_size(layout, Axis::Vertical, self.spacing, proposal, children)
    }

    fn place_children(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        children: &[LayoutChild],
    ) {
        let cross_fraction = self.alignment.fraction_in(layout.layout_direction());

        stack_place(
            layout,
            Axis::Vertical,
            self.spacing,
            cross_fraction,
            bounds,
            proposal,
            children,
        );
    }

    fn spacer_axis(&self) -> Option<Axis> {
        Some(Axis::Vertical)
    }

    fn text_baseline(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        children: &[LayoutChild],
        last: bool,
    ) -> Option<f32> {
        if children.is_empty() {
            return None;
        }

        let gap = gaps(layout, children, self.spacing);
        let total_gap: f32 = gap.iter().sum();
        let distributed = distribute(layout, Axis::Vertical, proposal, children, total_gap);

        let mut ys = Vec::with_capacity(children.len());
        let mut cursor = 0.0_f32;
        for (i, &(size, _)) in distributed.iter().enumerate() {
            ys.push(cursor);
            cursor += size.height + gap.get(i).copied().unwrap_or(0.0);
        }

        if last {
            for i in (0..children.len()).rev() {
                if let Some(b) = children[i].text_baseline(layout, distributed[i].1, true) {
                    return Some(ys[i] + b);
                }
            }
        } else {
            for i in 0..children.len() {
                if let Some(b) = children[i].text_baseline(layout, distributed[i].1, false) {
                    return Some(ys[i] + b);
                }
            }
        }

        None
    }
}

/// The layout of a horizontal stack: children left to right.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HStackLayout {
    /// Where shorter children go across the stack.
    pub alignment: VerticalAlignment,
    /// The gap between children; unset: the default, and none next to a spacer.
    pub spacing: Option<f32>,
}

impl ContainerLayout for HStackLayout {
    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let spacing = self.spacing.unwrap_or(DEFAULT_STACK_SPACING);
        out.badges.stack = true;
        out.metrics.guide = Some(crate::accessibility::inspect::LayoutGuideKind::Stack {
            axis: Axis::Horizontal,
            spacing,
        });
        out.property("axis", "horizontal");
        out.property("spacing", format!("{spacing:.1}"));
        out.property("alignment", format!("{:?}", self.alignment));
    }

    fn same_as(&self, other: &dyn std::any::Any) -> bool {
        crate::view::same_value(self, other)
    }

    fn has_rows(&self) -> bool {
        true
    }

    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        children: &[LayoutChild],
    ) -> Size {
        if let Some(last) = baseline_mode(self.alignment) {
            if children.is_empty() {
                return Size::default();
            }

            let metrics = measure_hstack_baseline(layout, self.spacing, proposal, children, last);

            return Size::new(metrics.total_width, metrics.total_height);
        }

        stack_size(layout, Axis::Horizontal, self.spacing, proposal, children)
    }

    fn place_children(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        children: &[LayoutChild],
    ) {
        if let Some(last) = baseline_mode(self.alignment) {
            if children.is_empty() {
                return;
            }

            let metrics = measure_hstack_baseline(layout, self.spacing, proposal, children, last);
            let group_offset = (bounds.height - metrics.total_height) * 0.5;
            let rtl = layout.layout_direction().is_rtl();
            let mut cursor = if rtl { bounds.max_x() } else { bounds.x };

            for (i, ((child, (size, offer)), baseline)) in children
                .iter()
                .zip(metrics.distributed)
                .zip(metrics.child_baselines)
                .enumerate()
            {
                let y = bounds.y + group_offset + (metrics.shared_baseline - baseline);
                let step = metrics.gaps.get(i).copied().unwrap_or(0.0);
                if rtl {
                    cursor -= size.width;
                    child.place(layout, Point::new(cursor, y), offer);
                    cursor -= step;
                } else {
                    child.place(layout, Point::new(cursor, y), offer);
                    cursor += size.width + step;
                }
            }

            return;
        }

        stack_place(
            layout,
            Axis::Horizontal,
            self.spacing,
            vertical_fraction(self.alignment),
            bounds,
            proposal,
            children,
        );
    }

    fn spacer_axis(&self) -> Option<Axis> {
        Some(Axis::Horizontal)
    }

    fn text_baseline(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        children: &[LayoutChild],
        last: bool,
    ) -> Option<f32> {
        if children.is_empty() {
            return None;
        }

        if let Some(align_last) = baseline_mode(self.alignment) {
            let metrics =
                measure_hstack_baseline(layout, self.spacing, proposal, children, align_last);
            if !metrics.has_text_baseline {
                return None;
            }
            if align_last == last {
                return Some(metrics.shared_baseline);
            }
            for ((child, &(_, offer)), &child_align_b) in children
                .iter()
                .zip(&metrics.distributed)
                .zip(&metrics.child_baselines)
            {
                if let Some(b) = child.text_baseline(layout, offer, last) {
                    return Some(metrics.shared_baseline - child_align_b + b);
                }
            }
            return None;
        }

        let gap = gaps(layout, children, self.spacing);
        let total_gap: f32 = gap.iter().sum();
        let distributed = distribute(layout, Axis::Horizontal, proposal, children, total_gap);
        let cross_extent = distributed
            .iter()
            .map(|(size, _)| size.height)
            .fold(0.0_f32, f32::max);
        let fraction = vertical_fraction(self.alignment);

        for (child, &(size, offer)) in children.iter().zip(&distributed) {
            if let Some(b) = child.text_baseline(layout, offer, last) {
                let y = (cross_extent - size.height) * fraction;
                return Some(y + b);
            }
        }

        None
    }
}

/// The layout of children on top of each other, later ones in front. The children of the highest
/// priority size the stack from the proposal, and the rest are offered that size.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ZStackLayout {
    /// Where each child goes in the stack.
    pub alignment: Alignment,
}

struct ZStackSizing {
    top_priority: f32,
    mixed: bool,
    size: Size,
}

fn z_stack_sizing(
    layout: &mut Layout<'_>,
    proposal: ProposedSize,
    children: &[LayoutChild],
) -> ZStackSizing {
    let priorities: Vec<f32> = children
        .iter()
        .map(|child| child.layout_priority(layout))
        .collect();
    let top_priority = priorities.iter().copied().reduce(f32::max).unwrap_or(0.0);
    let mixed = priorities.iter().any(|priority| *priority != top_priority);
    let mut size = Size::default();

    for (child, priority) in children.iter().zip(&priorities) {
        if *priority == top_priority {
            let fits = child.size_that_fits(layout, proposal);

            size.width = size.width.max(fits.width);
            size.height = size.height.max(fits.height);
        }
    }

    ZStackSizing {
        top_priority,
        mixed,
        size,
    }
}

impl ContainerLayout for ZStackLayout {
    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.badges.stack = true;
        out.property("axis", "layered");
        out.property("alignment", format!("{:?}", self.alignment));
    }

    fn same_as(&self, other: &dyn std::any::Any) -> bool {
        crate::view::same_value(self, other)
    }

    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        children: &[LayoutChild],
    ) -> Size {
        let sizing = z_stack_sizing(layout, proposal, children);

        if !sizing.mixed {
            return sizing.size;
        }

        // The lower priorities may still overflow what they are offered; the stack is the union.
        let mut result = sizing.size;
        let offered = ProposedSize {
            width: Some(sizing.size.width),
            height: Some(sizing.size.height),
        };

        for child in children {
            if child.layout_priority(layout) != sizing.top_priority {
                let size = child.size_that_fits(layout, offered);

                result.width = result.width.max(size.width);
                result.height = result.height.max(size.height);
            }
        }

        result
    }

    fn place_children(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        children: &[LayoutChild],
    ) {
        let sizing = z_stack_sizing(layout, proposal, children);
        let offered = ProposedSize {
            width: Some(sizing.size.width),
            height: Some(sizing.size.height),
        };

        let direction = layout.layout_direction();

        for child in children {
            let lower = sizing.mixed && child.layout_priority(layout) != sizing.top_priority;
            let child_proposal = if lower { offered } else { proposal };
            let size = child.size_that_fits(layout, child_proposal);

            child.place(
                layout,
                aligned_position_in(bounds, size, self.alignment, direction),
                child_proposal,
            );
        }
    }

    fn text_baseline(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        children: &[LayoutChild],
        last: bool,
    ) -> Option<f32> {
        let sizing = z_stack_sizing(layout, proposal, children);
        let total = self.size_that_fits(layout, proposal, children);
        let bounds = Rect::new(0.0, 0.0, total.width, total.height);
        let offered = ProposedSize {
            width: Some(sizing.size.width),
            height: Some(sizing.size.height),
        };

        let check = |layout: &mut Layout<'_>, child: &LayoutChild| -> Option<f32> {
            let lower = sizing.mixed && child.layout_priority(layout) != sizing.top_priority;
            let child_proposal = if lower { offered } else { proposal };
            let child_size = child.size_that_fits(layout, child_proposal);
            let pos = aligned_position(bounds, child_size, self.alignment);

            child
                .text_baseline(layout, child_proposal, last)
                .map(|b| pos.y + b)
        };

        if last {
            for child in children.iter().rev() {
                if let Some(b) = check(layout, child) {
                    return Some(b);
                }
            }
        } else {
            for child in children {
                if let Some(b) = check(layout, child) {
                    return Some(b);
                }
            }
        }

        None
    }
}

macro_rules! stack_view {
    ($name:ident, $layout:ident, $alignment:ty, $doc:literal) => {
        #[doc = $doc]
        #[derive(Default)]
        pub struct $name {
            layout: $layout,
            children: Vec<View>,
        }

        #[crate::dot_helpers]
        impl $name {
            pub fn new() -> Self {
                Self::default()
            }

            /// Adds a child, after those already added.
            pub fn child(mut self, child: impl IntoView) -> Self {
                self.children.push(child.into_view());

                self
            }

            /// Adds children, in order.
            pub fn children(mut self, children: impl IntoIterator<Item = impl IntoView>) -> Self {
                self.children
                    .extend(children.into_iter().map(IntoView::into_view));

                self
            }
        }

        impl IntoView for $name {
            fn into_view(self) -> View {
                container(self.layout, self.children)
            }
        }
    };
}

stack_view!(
    VStack,
    VStackLayout,
    HorizontalAlignment,
    "Children top to bottom."
);
stack_view!(
    HStack,
    HStackLayout,
    VerticalAlignment,
    "Children left to right."
);
stack_view!(
    ZStack,
    ZStackLayout,
    Alignment,
    "Children on top of each other, the first at the back."
);

#[crate::dot_helpers]
impl VStack {
    /// Where narrower children go across the stack.
    pub fn alignment(mut self, alignment: impl Into<HorizontalAlignment>) -> Self {
        let alignment = alignment.into();
        self.layout.alignment = alignment;

        self
    }

    /// The gap between children, instead of the default.
    pub fn spacing(mut self, spacing: impl Number) -> Self {
        let spacing = spacing.to_f32();
        self.layout.spacing = Some(spacing);

        self
    }
}

#[crate::dot_helpers]
impl HStack {
    /// Where shorter children go across the stack.
    pub fn alignment(mut self, alignment: impl Into<VerticalAlignment>) -> Self {
        let alignment = alignment.into();
        self.layout.alignment = alignment;

        self
    }

    /// The gap between children, instead of the default.
    pub fn spacing(mut self, spacing: impl Number) -> Self {
        let spacing = spacing.to_f32();
        self.layout.spacing = Some(spacing);

        self
    }
}

#[crate::dot_helpers]
impl ZStack {
    /// Where each child goes in the stack.
    pub fn alignment(mut self, alignment: impl Into<Alignment>) -> Self {
        let alignment = alignment.into();
        self.layout.alignment = alignment;

        self
    }
}

fn sanitize_min_length(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

struct SpacerElement {
    min_length: f32,
    axis: Option<Axis>,
}

impl ElementKind for SpacerElement {
    fn name(&self) -> &'static str {
        "Spacer"
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        let min = sanitize_min_length(self.min_length);
        let along = |proposed: Option<f32>| {
            let offered = proposed.filter(|value| !value.is_nan()).unwrap_or(min);

            min.max(offered)
        };

        match self.axis {
            Some(Axis::Horizontal) => Size::new(along(proposal.width), 0.0),
            Some(Axis::Vertical) => Size::new(0.0, along(proposal.height)),
            None => Size::new(along(proposal.width), along(proposal.height)),
        }
    }

    fn is_spacer(&mut self, _: &mut Layout<'_>, _: ElementId) -> bool {
        true
    }
}

/// Flexible space that grows along the axis of the stack it is in. Stacks leave no default gap next
/// to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spacer {
    min_length: f32,
}

#[crate::dot_helpers]
impl Spacer {
    /// A spacer of at least the default stack spacing.
    pub fn new() -> Self {
        Self {
            min_length: DEFAULT_STACK_SPACING,
        }
    }

    /// The shortest it gets.
    pub fn min_length(mut self, min_length: impl Number) -> Self {
        self.min_length = sanitize_min_length(min_length.to_f32());

        self
    }
}

impl Default for Spacer {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewNode for Spacer {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        crate::view::same_kind(self, other)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        context.tree().insert(SpacerElement {
            min_length: sanitize_min_length(self.min_length),
            axis: context.spacer_axis(),
        })
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let min_length = sanitize_min_length(self.min_length);
        let axis = context.spacer_axis();

        old.as_any()
            .and_then(|old| old.downcast_ref::<Spacer>())
            .is_some()
            && context
                .tree()
                .update_kind::<SpacerElement>(id, |spacer| {
                    if spacer.min_length == min_length && spacer.axis == axis {
                        return Change::None;
                    }

                    spacer.min_length = min_length;
                    spacer.axis = axis;

                    Change::Layout
                })
                .is_some()
    }
}

impl IntoView for Spacer {
    fn into_view(self) -> View {
        View::new(self)
    }
}

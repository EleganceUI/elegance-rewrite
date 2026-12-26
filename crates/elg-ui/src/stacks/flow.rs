//! Wrapping flow layouts: children placed along a main axis, breaking onto new lines when they
//! run out of room.

use crate::environment::prop::Number;
use crate::layout::container::{ContainerLayout, container};
use crate::layout::modifiers::LayoutChild;
use crate::layout::{DEFAULT_STACK_SPACING, Layout};
use crate::stacks::{
    cross_of, horizontal_fraction, main_of, main_proposed, make_proposal, vertical_fraction,
};
use crate::view::{IntoView, View};
use elg_geometry::{Axis, HorizontalAlignment, Point, ProposedSize, Rect, Size, VerticalAlignment};

fn sanitize_spacing(value: Option<f32>, fallback: f32) -> f32 {
    match value {
        Some(v) if v.is_finite() => v.max(0.0),
        Some(_) => 0.0,
        None => fallback,
    }
}

fn flow_limit(proposal: ProposedSize, axis: Axis) -> Option<f32> {
    let main = main_proposed(proposal, axis)?;

    if main.is_nan() {
        Some(0.0)
    } else if main.is_infinite() && main.is_sign_positive() {
        None
    } else {
        Some(main.max(0.0))
    }
}

struct FlowLine {
    start: usize,
    end: usize,
    main_len: f32,
    cross_len: f32,
}

struct FlowPlan {
    measured: Vec<(Size, ProposedSize)>,
    lines: Vec<FlowLine>,
    gap: f32,
    line_gap: f32,
}

fn plan_flow(
    layout: &mut Layout<'_>,
    axis: Axis,
    spacing: Option<f32>,
    line_spacing: Option<f32>,
    limit: Option<f32>,
    children: &[LayoutChild],
) -> FlowPlan {
    let gap = sanitize_spacing(spacing, DEFAULT_STACK_SPACING);
    let line_gap = sanitize_spacing(line_spacing, gap);
    let child_proposal = make_proposal(axis, limit, None);

    let mut measured = Vec::with_capacity(children.len());
    let mut lines: Vec<FlowLine> = Vec::new();

    for (index, child) in children.iter().enumerate() {
        let size = child.size_that_fits(layout, child_proposal);
        let child_main = main_of(size, axis);
        let child_cross = cross_of(size, axis);
        let child_main = if child_main.is_finite() {
            child_main.max(0.0)
        } else {
            0.0
        };
        let child_cross = if child_cross.is_finite() {
            child_cross.max(0.0)
        } else {
            0.0
        };

        measured.push((size, child_proposal));

        let fits_current = lines.last().is_some_and(|line| {
            limit.is_none_or(|max_main| line.main_len + gap + child_main <= max_main + 1e-3)
        });

        if fits_current {
            if let Some(line) = lines.last_mut() {
                line.end = index + 1;
                line.main_len += gap + child_main;
                line.cross_len = line.cross_len.max(child_cross);
            }
        } else {
            lines.push(FlowLine {
                start: index,
                end: index + 1,
                main_len: child_main,
                cross_len: child_cross,
            });
        }
    }

    FlowPlan {
        measured,
        lines,
        gap,
        line_gap,
    }
}

fn flow_size(
    layout: &mut Layout<'_>,
    axis: Axis,
    spacing: Option<f32>,
    line_spacing: Option<f32>,
    proposal: ProposedSize,
    children: &[LayoutChild],
) -> Size {
    if children.is_empty() {
        return Size::default();
    }

    let limit = flow_limit(proposal, axis);
    let plan = plan_flow(layout, axis, spacing, line_spacing, limit, children);
    let total_main = plan
        .lines
        .iter()
        .map(|line| line.main_len)
        .fold(0.0_f32, f32::max);
    let total_cross = plan.lines.iter().map(|line| line.cross_len).sum::<f32>()
        + plan.line_gap * plan.lines.len().saturating_sub(1) as f32;

    match axis {
        Axis::Horizontal => Size::new(total_main, total_cross),
        Axis::Vertical => Size::new(total_cross, total_main),
    }
}

struct FlowSpec {
    axis: Axis,
    spacing: Option<f32>,
    line_spacing: Option<f32>,
    item_fraction: f32,
    line_fraction: f32,
}

fn flow_place(layout: &mut Layout<'_>, spec: FlowSpec, bounds: Rect, children: &[LayoutChild]) {
    if children.is_empty() {
        return;
    }

    let available_main = main_of(bounds.size(), spec.axis).max(0.0);
    let plan = plan_flow(
        layout,
        spec.axis,
        spec.spacing,
        spec.line_spacing,
        Some(available_main),
        children,
    );
    let rtl_horizontal = spec.axis == Axis::Horizontal && layout.layout_direction().is_rtl();
    let mut cross_cursor = 0.0_f32;

    for line in &plan.lines {
        let slack = (available_main - line.main_len).max(0.0);
        let mut main_cursor = if rtl_horizontal {
            spec.line_fraction * slack + line.main_len
        } else {
            spec.line_fraction * slack
        };

        for (child, &(size, child_proposal)) in children[line.start..line.end]
            .iter()
            .zip(&plan.measured[line.start..line.end])
        {
            let child_main = main_of(size, spec.axis).max(0.0);
            let child_cross = cross_of(size, spec.axis).max(0.0);
            let item_cross =
                cross_cursor + spec.item_fraction * (line.cross_len - child_cross).max(0.0);

            let origin = if rtl_horizontal {
                main_cursor -= child_main;
                Point::new(bounds.x + main_cursor, bounds.y + item_cross)
            } else {
                match spec.axis {
                    Axis::Horizontal => Point::new(bounds.x + main_cursor, bounds.y + item_cross),
                    Axis::Vertical => Point::new(bounds.x + item_cross, bounds.y + main_cursor),
                }
            };

            child.place(layout, origin, child_proposal);
            if rtl_horizontal {
                main_cursor -= plan.gap;
            } else {
                main_cursor += child_main + plan.gap;
            }
        }

        cross_cursor += line.cross_len + plan.line_gap;
    }
}

/// The layout of children placed left to right, wrapping onto new rows when a row runs out of
/// width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HFlowLayout {
    /// Where shorter children go within their row.
    pub alignment: VerticalAlignment,
    /// Where narrower rows go across the container width.
    pub line_alignment: HorizontalAlignment,
    /// The horizontal gap between children in a row, or the default when unset.
    pub spacing: Option<f32>,
    /// The vertical gap between rows, defaulting to `spacing`.
    pub line_spacing: Option<f32>,
}

impl Default for HFlowLayout {
    fn default() -> Self {
        Self {
            alignment: VerticalAlignment::Center,
            line_alignment: HorizontalAlignment::Leading,
            spacing: None,
            line_spacing: None,
        }
    }
}

impl ContainerLayout for HFlowLayout {
    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.badges.stack = true;
        out.property("axis", "horizontal-flow");
        out.property("alignment", format!("{:?}", self.alignment));
        out.property("line alignment", format!("{:?}", self.line_alignment));
        out.property(
            "spacing",
            format!("{:.1} pt", self.spacing.unwrap_or(DEFAULT_STACK_SPACING)),
        );
        if let Some(ls) = self.line_spacing {
            out.property("line spacing", format!("{ls:.1} pt"));
        }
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
        flow_size(
            layout,
            Axis::Horizontal,
            self.spacing,
            self.line_spacing,
            proposal,
            children,
        )
    }

    fn place_children(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        _proposal: ProposedSize,
        children: &[LayoutChild],
    ) {
        let line_fraction = self.line_alignment.fraction_in(layout.layout_direction());

        flow_place(
            layout,
            FlowSpec {
                axis: Axis::Horizontal,
                spacing: self.spacing,
                line_spacing: self.line_spacing,
                item_fraction: vertical_fraction(self.alignment),
                line_fraction,
            },
            bounds,
            children,
        );
    }
}

/// The layout of children placed top to bottom, wrapping onto new columns when a column runs out of
/// height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VFlowLayout {
    /// Where narrower children go within their column.
    pub alignment: HorizontalAlignment,
    /// Where shorter columns go across the container height.
    pub line_alignment: VerticalAlignment,
    /// The vertical gap between children in a column, or the default when unset.
    pub spacing: Option<f32>,
    /// The horizontal gap between columns, defaulting to `spacing`.
    pub line_spacing: Option<f32>,
}

impl Default for VFlowLayout {
    fn default() -> Self {
        Self {
            alignment: HorizontalAlignment::Center,
            line_alignment: VerticalAlignment::Top,
            spacing: None,
            line_spacing: None,
        }
    }
}

impl ContainerLayout for VFlowLayout {
    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        out.badges.stack = true;
        out.property("axis", "vertical-flow");
        out.property("alignment", format!("{:?}", self.alignment));
        out.property("line alignment", format!("{:?}", self.line_alignment));
        out.property(
            "spacing",
            format!("{:.1} pt", self.spacing.unwrap_or(DEFAULT_STACK_SPACING)),
        );
        if let Some(ls) = self.line_spacing {
            out.property("line spacing", format!("{ls:.1} pt"));
        }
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
        flow_size(
            layout,
            Axis::Vertical,
            self.spacing,
            self.line_spacing,
            proposal,
            children,
        )
    }

    fn place_children(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        _proposal: ProposedSize,
        children: &[LayoutChild],
    ) {
        flow_place(
            layout,
            FlowSpec {
                axis: Axis::Vertical,
                spacing: self.spacing,
                line_spacing: self.line_spacing,
                item_fraction: horizontal_fraction(self.alignment),
                line_fraction: vertical_fraction(self.line_alignment),
            },
            bounds,
            children,
        );
    }
}

/// Children left to right, wrapping onto new rows when they exceed the available width.
#[derive(Default)]
pub struct HFlow {
    layout: HFlowLayout,
    children: Vec<View>,
}

#[crate::dot_helpers]
impl HFlow {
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

    /// Where shorter children sit vertically within each row.
    pub fn alignment(mut self, alignment: impl Into<VerticalAlignment>) -> Self {
        self.layout.alignment = alignment.into();

        self
    }

    /// Where narrower rows sit horizontally within the container width.
    pub fn line_alignment(mut self, alignment: impl Into<HorizontalAlignment>) -> Self {
        self.layout.line_alignment = alignment.into();

        self
    }

    /// The horizontal gap between children in the same row.
    pub fn spacing(mut self, spacing: impl Number) -> Self {
        self.layout.spacing = Some(spacing.to_f32());

        self
    }

    /// The vertical gap between wrapped rows.
    pub fn line_spacing(mut self, spacing: impl Number) -> Self {
        self.layout.line_spacing = Some(spacing.to_f32());

        self
    }
}

impl IntoView for HFlow {
    fn into_view(self) -> View {
        container(self.layout, self.children)
    }
}

/// Children top to bottom, wrapping onto new columns when they exceed the available height.
#[derive(Default)]
pub struct VFlow {
    layout: VFlowLayout,
    children: Vec<View>,
}

#[crate::dot_helpers]
impl VFlow {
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

    /// Where narrower children sit horizontally within each column.
    pub fn alignment(mut self, alignment: impl Into<HorizontalAlignment>) -> Self {
        self.layout.alignment = alignment.into();

        self
    }

    /// Where shorter columns sit vertically within the container height.
    pub fn line_alignment(mut self, alignment: impl Into<VerticalAlignment>) -> Self {
        self.layout.line_alignment = alignment.into();

        self
    }

    /// The vertical gap between children in the same column.
    pub fn spacing(mut self, spacing: impl Number) -> Self {
        self.layout.spacing = Some(spacing.to_f32());

        self
    }

    /// The horizontal gap between wrapped columns.
    pub fn line_spacing(mut self, spacing: impl Number) -> Self {
        self.layout.line_spacing = Some(spacing.to_f32());

        self
    }
}

impl IntoView for VFlow {
    fn into_view(self) -> View {
        container(self.layout, self.children)
    }
}

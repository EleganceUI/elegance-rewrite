//! Grids: views in columns and rows.
//!
//! [`VGrid`] and [`HGrid`] flow their children into tracks, a line at a time. [`Grid`] is a table of
//! [`GridRow`]s whose columns are as wide as their widest cell. None of them makes only what is in
//! sight: every child is made.

use crate::environment::prop::{Number, Prop};
use crate::layout::container::{ContainerLayout, container};
use crate::layout::modifiers::{LayoutChild, LayoutModifier};
use crate::layout::{DEFAULT_STACK_SPACING, Layout, aligned_position_in};
use crate::stacks::grid::{GridItem, GridTrack, grid_tracks_length, resolve_grid_tracks};
use crate::view::foreach::ForEach;
use crate::view::{IntoView, View};
use elg_geometry::{
    Alignment, Axis, HorizontalAlignment, Point, ProposedSize, Rect, Size, VerticalAlignment,
};
use std::sync::atomic::{AtomicU64, Ordering};

/// What a grid reads of a view that is a cell of it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GridCell {
    /// How many columns the cell spans, at least 1. Unset: one.
    pub columns: Option<usize>,
    /// Where the view sits in its cell. Unset: what the column, the row and the grid say.
    pub alignment: Option<Alignment>,
    /// Where the views of a column sit in it, read from the first view of the column that says.
    pub column_alignment: Option<HorizontalAlignment>,
    /// The row it is a cell of, for a view that is made by a [`GridRow`].
    row: Option<RowKey>,
}

/// Which row a cell is of, and where in it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RowKey {
    /// The row, told from the others by number.
    id: u64,
    /// The place in the row, from 0.
    index: usize,
    alignment: Option<VerticalAlignment>,
}

impl GridCell {
    /// This, and what `inner` says where this does not.
    pub(crate) fn over(self, inner: GridCell) -> GridCell {
        GridCell {
            columns: self.columns.or(inner.columns),
            alignment: self.alignment.or(inner.alignment),
            column_alignment: self.column_alignment.or(inner.column_alignment),
            row: self.row.or(inner.row),
        }
    }
}

/// Says what a grid reads of the view: the modifier of `grid_cell_*` and what a row puts on a cell.
struct GridCellModifier(GridCell);

impl LayoutModifier for GridCellModifier {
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

    fn grid_cell(&self) -> Option<GridCell> {
        Some(self.0)
    }
}

/// The modifiers that say what a grid is to do with a view.
#[crate::dot_helpers]
pub trait GridExt: IntoView + Sized {
    /// Makes the view a cell of that many columns of a [`Grid`], at least one.
    fn grid_cell_columns(self, count: usize) -> View {
        self.with_cell(GridCell {
            columns: Some(count.max(1)),
            ..GridCell::default()
        })
    }

    /// Where the view sits in its cell, instead of what the column, the row and the grid say.
    fn grid_cell_alignment(self, alignment: impl Into<Alignment>) -> View {
        self.with_cell(GridCell {
            alignment: Some(alignment.into()),
            ..GridCell::default()
        })
    }

    /// Where the views of the column of this one sit in it, unless a view says otherwise. The first
    /// view of a column that says it is the one that counts.
    fn grid_column_alignment(self, alignment: impl Into<HorizontalAlignment>) -> View {
        self.with_cell(GridCell {
            column_alignment: Some(alignment.into()),
            ..GridCell::default()
        })
    }

    #[doc(hidden)]
    fn with_cell(self, cell: GridCell) -> View {
        use crate::layout::modifiers::ViewExt;

        self.layout_modifier(GridCellModifier(cell))
    }
}

impl<V: IntoView> GridExt for V {}

/// Where an along-length goes in a proposal, for the axis the lines of a grid flow along.
fn proposal_of(flow: Axis, across: Option<f32>, along: Option<f32>) -> ProposedSize {
    match flow {
        Axis::Vertical => ProposedSize {
            width: across,
            height: along,
        },
        Axis::Horizontal => ProposedSize {
            width: along,
            height: across,
        },
    }
}

/// The lengths of a size across the tracks and along the lines.
fn split(flow: Axis, size: Size) -> (f32, f32) {
    match flow {
        Axis::Vertical => (size.width, size.height),
        Axis::Horizontal => (size.height, size.width),
    }
}

/// A length that can be shared: not a missing one and not an infinite one.
fn finite(length: Option<f32>) -> Option<f32> {
    length.filter(|length| length.is_finite())
}

fn horizontal_fraction(alignment: HorizontalAlignment) -> f32 {
    match alignment {
        HorizontalAlignment::Leading => 0.0,
        HorizontalAlignment::Center => 0.5,
        HorizontalAlignment::Trailing => 1.0,
    }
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

/// The layout of [`VGrid`] and [`HGrid`]: children flow into lines of as many cells as there are
/// tracks.
#[derive(Debug, Clone, PartialEq)]
struct LineGridLayout {
    /// The axis lines are laid along: tracks are across it. Vertical for a `VGrid`.
    flow: Axis,
    items: Vec<GridItem>,
    alignment: Alignment,
    /// The gap between lines, and between the tracks that have no gap of their own. Unset: 8.
    spacing: Option<f32>,
}

impl LineGridLayout {
    fn tracks(&self, across: Option<f32>) -> Vec<GridTrack> {
        resolve_grid_tracks(&self.items, finite(across), self.spacing)
    }

    /// How long each line is along the flow: the longest of its cells at their track's width.
    fn line_lengths(
        &self,
        layout: &mut Layout<'_>,
        tracks: &[GridTrack],
        children: &[LayoutChild],
    ) -> Vec<f32> {
        children
            .chunks(tracks.len().max(1))
            .map(|line| {
                line.iter()
                    .zip(tracks)
                    .map(|(child, track)| {
                        let ask = proposal_of(self.flow, Some(track.size), None);

                        split(self.flow, child.size_that_fits(layout, ask)).1
                    })
                    .fold(0.0, f32::max)
            })
            .collect()
    }

    fn gap(&self) -> f32 {
        self.spacing.unwrap_or(DEFAULT_STACK_SPACING)
    }

    fn across(&self, proposal: ProposedSize) -> Option<f32> {
        split_proposal(self.flow, proposal).0
    }
}

/// The offered lengths across the tracks and along the lines.
fn split_proposal(flow: Axis, proposal: ProposedSize) -> (Option<f32>, Option<f32>) {
    match flow {
        Axis::Vertical => (proposal.width, proposal.height),
        Axis::Horizontal => (proposal.height, proposal.width),
    }
}

impl ContainerLayout for LineGridLayout {
    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let gap = self.gap();
        out.badges.grid = true;
        out.metrics.guide = Some(crate::accessibility::inspect::LayoutGuideKind::Grid {
            h_spacing: gap,
            v_spacing: gap,
        });
        out.property(
            "flow",
            if self.flow == Axis::Vertical {
                "vertical"
            } else {
                "horizontal"
            },
        );
        out.property("tracks", self.items.len());
        out.property("spacing", format!("{gap:.1}"));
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
        let tracks = self.tracks(self.across(proposal));
        let lines = self.line_lengths(layout, &tracks, children);
        let gaps = self.gap() * lines.len().saturating_sub(1) as f32;
        let across = grid_tracks_length(&tracks);
        let along = lines.iter().sum::<f32>() + gaps;

        match self.flow {
            Axis::Vertical => Size::new(across, along),
            Axis::Horizontal => Size::new(along, across),
        }
    }

    fn place_children(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        _proposal: ProposedSize,
        children: &[LayoutChild],
    ) {
        let (room, origin_across, origin_along) = match self.flow {
            Axis::Vertical => (bounds.width, bounds.x, bounds.y),
            Axis::Horizontal => (bounds.height, bounds.y, bounds.x),
        };
        let tracks = self.tracks(Some(room));
        let lines = self.line_lengths(layout, &tracks, children);
        let slack = (room - grid_tracks_length(&tracks)).max(0.0);
        let fraction = match self.flow {
            Axis::Vertical => horizontal_fraction(self.alignment.horizontal),
            Axis::Horizontal => vertical_fraction(self.alignment.vertical),
        };
        let gap = self.gap();
        let mut along = origin_along;

        for (line, length) in children.chunks(tracks.len().max(1)).zip(&lines) {
            let mut across = origin_across + slack * fraction;

            for (child, track) in line.iter().zip(&tracks) {
                let cell = match self.flow {
                    Axis::Vertical => Rect::new(across, along, track.size, *length),
                    Axis::Horizontal => Rect::new(along, across, *length, track.size),
                };
                let alignment = child
                    .grid_cell(layout)
                    .alignment
                    .or(track.alignment)
                    .unwrap_or(self.alignment);

                place_in(layout, child, cell, alignment);

                across += track.size + track.spacing;
            }

            along += length + gap;
        }
    }
}

/// Offers `child` all of `cell` and puts it there as `alignment` says.
fn place_in(layout: &mut Layout<'_>, child: &LayoutChild, cell: Rect, alignment: Alignment) {
    let offer = ProposedSize {
        width: Some(cell.width),
        height: Some(cell.height),
    };
    let size = child.size_that_fits(layout, offer);
    let direction = layout.layout_direction();

    child.place(
        layout,
        aligned_position_in(cell, size, alignment, direction),
        offer,
    );
}

macro_rules! line_grid {
    ($name:ident, $flow:expr, $tracks:literal, $doc:literal) => {
        #[doc = $doc]
        pub struct $name {
            layout: LineGridLayout,
            children: Vec<View>,
        }

        #[crate::dot_helpers]
        impl $name {
            #[doc = concat!("A grid with ", $tracks, " of the sizes of `items`, and one flexible one with none.")]
            pub fn new(items: impl IntoIterator<Item = GridItem>) -> Self {
                Self {
                    layout: LineGridLayout {
                        flow: $flow,
                        items: items.into_iter().collect(),
                        alignment: Alignment::CENTER,
                        spacing: None,
                    },
                    children: Vec::new(),
                }
            }

            /// Where a view sits in its cell, unless the track or the view says otherwise.
            pub fn alignment(mut self, alignment: impl Into<Alignment>) -> Self {
                self.layout.alignment = alignment.into();

                self
            }

            /// The space between lines, and between tracks that have none of their own.
            pub fn spacing(mut self, spacing: impl Number) -> Self {
                self.layout.spacing = Some(spacing.to_f32());

                self
            }

            /// Adds a view after the others.
            pub fn child(mut self, child: impl IntoView) -> Self {
                self.children.push(child.into_view());

                self
            }

            /// Adds views after the others.
            pub fn children(mut self, children: impl IntoIterator<Item = View>) -> Self {
                self.children.extend(children);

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

line_grid!(
    VGrid,
    Axis::Vertical,
    "columns",
    "Children in columns, a row after the other: the columns are the tracks, and the row is as tall as its tallest cell."
);
line_grid!(
    HGrid,
    Axis::Horizontal,
    "rows",
    "Children in rows, a column after the other: the rows are the tracks, and the column is as wide as its widest cell."
);

/// The layout of a [`Grid`].
#[derive(Debug, Clone, PartialEq)]
struct TableLayout {
    alignment: Alignment,
    horizontal_spacing: Option<f32>,
    vertical_spacing: Option<f32>,
}

/// A cell of a row, as the table sees it.
struct Cell {
    child: LayoutChild,
    column: usize,
    span: usize,
    values: GridCell,
}

/// A row: the cells of a [`GridRow`], or one view across the width of the table.
struct Row {
    cells: Vec<Cell>,
    alignment: Option<VerticalAlignment>,
    /// For a view that is not in a row, which takes the whole width.
    full: Option<(LayoutChild, GridCell)>,
}

/// How a table is measured: what it is made of and what the lengths are.
struct Measured {
    rows: Vec<Row>,
    widths: Vec<f32>,
    heights: Vec<f32>,
    content_width: f32,
    content_height: f32,
}

impl TableLayout {
    fn horizontal_gap(&self) -> f32 {
        self.horizontal_spacing.unwrap_or(DEFAULT_STACK_SPACING)
    }

    fn vertical_gap(&self) -> f32 {
        self.vertical_spacing.unwrap_or(DEFAULT_STACK_SPACING)
    }

    /// The children as rows: the cells of one row, as their keys say, together, and any other child
    /// a row of its own.
    fn rows_of(layout: &mut Layout<'_>, children: &[LayoutChild]) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        let mut current: Option<(u64, usize)> = None;

        for child in children {
            let values = child.grid_cell(layout);
            let Some(key) = values.row else {
                current = None;
                rows.push(Row {
                    cells: Vec::new(),
                    alignment: None,
                    full: Some((*child, values)),
                });

                continue;
            };
            let continues = current.is_some_and(|(id, index)| id == key.id && key.index > index);

            if !continues {
                rows.push(Row {
                    cells: Vec::new(),
                    alignment: key.alignment,
                    full: None,
                });
            }

            current = Some((key.id, key.index));

            if let Some(row) = rows.last_mut() {
                let column = row.cells.last().map_or(0, |last| last.column + last.span);

                row.cells.push(Cell {
                    child: *child,
                    column,
                    span: values.columns.unwrap_or(1).max(1),
                    values,
                });
            }
        }

        rows
    }

    /// The widths of the columns for `width`, and the heights of the rows at them.
    fn measure(
        &self,
        layout: &mut Layout<'_>,
        children: &[LayoutChild],
        width: Option<f32>,
    ) -> Measured {
        let rows = Self::rows_of(layout, children);
        let columns = rows
            .iter()
            .flat_map(|row| row.cells.iter())
            .map(|cell| cell.column + cell.span)
            .max()
            .unwrap_or(0);
        let gap = self.horizontal_gap();
        let (mut widths, maxima) = Self::ideal_widths(layout, &rows, columns, gap);
        let mut maxima = maxima;
        let gaps = gap * columns.saturating_sub(1) as f32;

        if let Some(width) = finite(width) {
            fit_columns(&mut widths, &mut maxima, width - gaps);
        }

        let content_width = if columns == 0 {
            // Only views across the whole width: the widest of them at the width there is.
            rows.iter()
                .filter_map(|row| row.full)
                .map(|(child, _)| {
                    let ask = ProposedSize {
                        width: finite(width),
                        height: None,
                    };

                    child.size_that_fits(layout, ask).width
                })
                .fold(0.0, f32::max)
        } else {
            widths.iter().sum::<f32>() + gaps
        };

        let heights = self.row_heights(layout, &rows, &widths, content_width);
        let content_height = heights.iter().sum::<f32>()
            + self.vertical_gap() * heights.len().saturating_sub(1) as f32;

        Measured {
            rows,
            widths,
            heights,
            content_width,
            content_height,
        }
    }

    /// The width each column wants, and how far its cells would go; spanning cells make columns
    /// wider by what they lack, shared equally.
    fn ideal_widths(
        layout: &mut Layout<'_>,
        rows: &[Row],
        columns: usize,
        gap: f32,
    ) -> (Vec<f32>, Vec<f32>) {
        let mut widths = vec![0.0_f32; columns];
        let mut maxima = vec![0.0_f32; columns];
        let ideal = ProposedSize::default();
        let wide = ProposedSize {
            width: Some(f32::INFINITY),
            height: None,
        };
        let mut spanning = Vec::new();

        for cell in rows.iter().flat_map(|row| row.cells.iter()) {
            if cell.span > 1 {
                spanning.push(cell);

                continue;
            }

            let raw_wants = cell.child.size_that_fits(layout, ideal).width;
            let wants = if raw_wants.is_finite() {
                raw_wants.max(0.0)
            } else {
                0.0
            };
            let raw_reaches = cell.child.size_that_fits(layout, wide).width;
            let reaches = if raw_reaches.is_nan() {
                0.0
            } else {
                raw_reaches.max(0.0)
            };

            widths[cell.column] = widths[cell.column].max(wants);
            maxima[cell.column] = maxima[cell.column].max(reaches).max(widths[cell.column]);
        }

        // The narrowest first, so that what a short one adds helps the longer ones.
        spanning.sort_by_key(|cell| cell.span);

        for cell in spanning {
            let columns = cell.column..(cell.column + cell.span).min(widths.len());
            if columns.is_empty() {
                continue;
            }

            let gaps = gap * (columns.len().saturating_sub(1)) as f32;
            let have: f32 = widths[columns.clone()].iter().sum::<f32>() + gaps;
            let raw_wants = cell.child.size_that_fits(layout, ideal).width;
            let wants = if raw_wants.is_finite() {
                raw_wants.max(0.0)
            } else {
                0.0
            };

            if wants > have {
                let each = (wants - have) / columns.len() as f32;

                for column in columns.clone() {
                    widths[column] += each;
                    maxima[column] = maxima[column].max(widths[column]);
                }
            }

            let raw_reaches = cell.child.size_that_fits(layout, wide).width;
            let reaches = if raw_reaches.is_nan() {
                0.0
            } else {
                raw_reaches.max(0.0)
            };

            if reaches.is_infinite() {
                for column in columns {
                    maxima[column] = f32::INFINITY;
                }
            } else {
                let have_max: f32 = maxima[columns.clone()].iter().sum::<f32>() + gaps;
                if have_max.is_finite() && reaches > have_max {
                    let each = (reaches - have_max) / columns.len() as f32;

                    for column in columns {
                        maxima[column] += each;
                    }
                }
            }
        }

        (widths, maxima)
    }

    fn row_heights(
        &self,
        layout: &mut Layout<'_>,
        rows: &[Row],
        widths: &[f32],
        content_width: f32,
    ) -> Vec<f32> {
        rows.iter()
            .map(|row| match row.full {
                Some((child, _)) => {
                    let ask = ProposedSize {
                        width: Some(content_width),
                        height: None,
                    };

                    child.size_that_fits(layout, ask).height
                }
                None => row
                    .cells
                    .iter()
                    .map(|cell| {
                        let ask = ProposedSize {
                            width: Some(self.span_width(widths, cell)),
                            height: None,
                        };

                        cell.child.size_that_fits(layout, ask).height
                    })
                    .fold(0.0, f32::max),
            })
            .collect()
    }

    /// The width of the columns a cell spans and the gaps between them.
    fn span_width(&self, widths: &[f32], cell: &Cell) -> f32 {
        let end = (cell.column + cell.span).min(widths.len());
        let columns = &widths[cell.column.min(end)..end];

        columns.iter().sum::<f32>() + self.horizontal_gap() * columns.len().saturating_sub(1) as f32
    }

    /// The alignment of the cells of each column that says: the first that does.
    fn column_alignments(rows: &[Row], columns: usize) -> Vec<Option<HorizontalAlignment>> {
        let mut alignments = vec![None; columns];

        for cell in rows.iter().flat_map(|row| row.cells.iter()) {
            if let Some(alignment) = cell.values.column_alignment
                && let Some(slot) = alignments.get_mut(cell.column)
                && slot.is_none()
            {
                *slot = Some(alignment);
            }
        }

        alignments
    }
}

/// Gives the columns the room `width` leaves for them: where there is more than they want, the
/// columns that can grow share it, each up to as far as its cells would go; where there is less,
/// every column is made as much narrower.
fn fit_columns(widths: &mut [f32], maxima: &mut [f32], width: f32) {
    if !width.is_finite() {
        return;
    }

    let width = width.max(0.0);
    let ideal: f32 = widths.iter().sum();

    if !ideal.is_finite() {
        return;
    }

    if width < ideal {
        let scale = if ideal > 0.0 {
            (width / ideal).max(0.0)
        } else {
            0.0
        };

        for column in widths.iter_mut() {
            *column *= scale;
        }

        return;
    }

    let mut extra = width - ideal;

    while extra > 0.01 {
        let growing: Vec<usize> = (0..widths.len())
            .filter(|&column| maxima[column] > widths[column])
            .collect();

        if growing.is_empty() {
            break;
        }

        let share = extra / growing.len() as f32;
        let mut taken = 0.0;

        for column in growing {
            let take = share.min(maxima[column] - widths[column]);

            widths[column] += take;
            taken += take;
        }

        if taken <= f32::EPSILON {
            break;
        }

        extra -= taken;
    }
}

impl ContainerLayout for TableLayout {
    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let h = self.horizontal_spacing.unwrap_or(DEFAULT_STACK_SPACING);
        let v = self.vertical_spacing.unwrap_or(DEFAULT_STACK_SPACING);
        out.badges.grid = true;
        out.metrics.guide = Some(crate::accessibility::inspect::LayoutGuideKind::Grid {
            h_spacing: h,
            v_spacing: v,
        });
        out.property("h spacing", format!("{h:.1}"));
        out.property("v spacing", format!("{v:.1}"));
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
        let measured = self.measure(layout, children, proposal.width);

        Size::new(measured.content_width, measured.content_height)
    }

    fn place_children(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        _proposal: ProposedSize,
        children: &[LayoutChild],
    ) {
        let measured = self.measure(layout, children, Some(bounds.width));
        let slack = (bounds.width - measured.content_width).max(0.0);
        let left = bounds.x + slack * horizontal_fraction(self.alignment.horizontal);
        let column_alignments = Self::column_alignments(&measured.rows, measured.widths.len());
        let gap = self.horizontal_gap();
        let mut y = bounds.y;

        for (row, height) in measured.rows.iter().zip(&measured.heights) {
            if let Some((child, values)) = row.full {
                let cell = Rect::new(left, y, measured.content_width, *height);

                place_in(
                    layout,
                    &child,
                    cell,
                    values.alignment.unwrap_or(self.alignment),
                );
            }

            for cell in &row.cells {
                let before: f32 = measured.widths[..cell.column.min(measured.widths.len())]
                    .iter()
                    .map(|width| width + gap)
                    .sum();
                let rect = Rect::new(
                    left + before,
                    y,
                    self.span_width(&measured.widths, cell),
                    *height,
                );
                let alignment = cell.values.alignment.unwrap_or(Alignment {
                    horizontal: column_alignments
                        .get(cell.column)
                        .copied()
                        .flatten()
                        .unwrap_or(self.alignment.horizontal),
                    vertical: row.alignment.unwrap_or(self.alignment.vertical),
                });

                place_in(layout, &cell.child, rect, alignment);
            }

            y += height + self.vertical_gap();
        }
    }
}

/// A table: its [`GridRow`]s are rows, and a column is as wide as its widest cell. A view that is
/// not in a row is a row of its own across the whole width.
pub struct Grid {
    layout: TableLayout,
    children: Vec<View>,
}

impl Default for Grid {
    fn default() -> Self {
        Self::new()
    }
}

#[crate::dot_helpers]
impl Grid {
    pub fn new() -> Self {
        Self {
            layout: TableLayout {
                alignment: Alignment::CENTER,
                horizontal_spacing: None,
                vertical_spacing: None,
            },
            children: Vec::new(),
        }
    }

    /// Where a cell sits in its place, unless the cell, its column or its row says otherwise.
    pub fn alignment(mut self, alignment: impl Into<Alignment>) -> Self {
        self.layout.alignment = alignment.into();

        self
    }

    /// The space between columns, instead of the default.
    pub fn horizontal_spacing(mut self, spacing: impl Number) -> Self {
        self.layout.horizontal_spacing = Some(spacing.to_f32());

        self
    }

    /// The space between rows, instead of the default.
    pub fn vertical_spacing(mut self, spacing: impl Number) -> Self {
        self.layout.vertical_spacing = Some(spacing.to_f32());

        self
    }

    /// Adds a row, or a view across the whole width, after the others.
    pub fn child(mut self, child: impl IntoView) -> Self {
        self.children.push(child.into_view());

        self
    }

    /// Adds views after the others.
    pub fn children(mut self, children: impl IntoIterator<Item = View>) -> Self {
        self.children.extend(children);

        self
    }
}

impl IntoView for Grid {
    fn into_view(self) -> View {
        container(self.layout, self.children)
    }
}

/// The number of the next row: rows are told from each other by it.
static NEXT_ROW: AtomicU64 = AtomicU64::new(1);

/// A row of a [`Grid`]: its views are the cells.
#[derive(Default)]
pub struct GridRow {
    alignment: Option<VerticalAlignment>,
    cells: Vec<View>,
}

#[crate::dot_helpers]
impl GridRow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Where the cells sit in the height of the row, instead of where the grid says.
    pub fn alignment(mut self, alignment: impl Into<VerticalAlignment>) -> Self {
        self.alignment = Some(alignment.into());

        self
    }

    /// Adds a cell after the others.
    pub fn child(mut self, cell: impl IntoView) -> Self {
        self.cells.push(cell.into_view());

        self
    }

    /// Adds cells after the others.
    pub fn children(mut self, cells: impl IntoIterator<Item = View>) -> Self {
        self.cells.extend(cells);

        self
    }
}

impl IntoView for GridRow {
    /// The cells, each saying which row it is of and its place in it, as a list that a layout
    /// around sees through: they are the children of the grid.
    fn into_view(self) -> View {
        let id = NEXT_ROW.fetch_add(1, Ordering::Relaxed);
        let alignment = self.alignment;
        let cells: Vec<View> = self
            .cells
            .into_iter()
            .enumerate()
            .map(|(index, cell)| {
                let row = RowKey {
                    id,
                    index,
                    alignment,
                };

                cell.with_cell(GridCell {
                    row: Some(row),
                    ..GridCell::default()
                })
            })
            .collect();
        let places: Vec<usize> = (0..cells.len()).collect();

        ForEach::new(
            Prop::Value(places),
            |index: &usize| *index,
            move |index: &usize| cells[*index].clone(),
        )
        .into_view()
    }
}

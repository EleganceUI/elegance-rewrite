//! The table: a virtualized multi-column data view with sticky clickable sort headers, draggable
//! column resizing, shared column widths across header and rows, and optional row selection.

use crate::accessibility::{AccessRole, AccessibilitySpec, with_accessibility};
use crate::controls::button::{Button, ButtonConfiguration, ButtonExt, ButtonStyle};
use crate::controls::control::IntoBinding;
use crate::controls::row_selection::{Selection, SelectionExt};
use crate::environment::EnvironmentValues;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Number, Prop};
use crate::events::gestures::{AxisDragTracker, AxisDragUpdate, DragAxis};
use crate::events::handlers::EventExt;
use crate::events::{PointerKind, PointerStyle};
use crate::graphics::decoration::DecorationExt;
use crate::graphics::effects::EffectsExt;
use crate::graphics::shapes::{Rectangle, Shape, ShapeExt};
use crate::layout::container::{ContainerLayout, container};
use crate::layout::modifiers::{FlexibleFrameOptions, LayoutChild, ViewExt};
use crate::layout::{Layout, aligned_position_in};
use crate::scroll::ScrollView;
use crate::stacks::lazy::{LazyVStack, StackSeparators};
use crate::stacks::{HStack, Spacer, VStack};
use crate::styles::theme::ThemeColor;
use crate::text::Text;
use crate::text::font::{Font, FontExt, Weight};
use crate::tree::ElementId;
use crate::view::foreach::{ForEach, IntoItemKey, ItemKey};
use crate::view::update::{UpdateOutcome, ViewSlot};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::throw_usage;
use elg_geometry::{
    Alignment, EdgeInsets, HorizontalAlignment, ProposedSize, Rect, Size, VerticalAlignment,
};
use elg_paint::{Color, ShapeStyle};
use elg_platform::PointerButton;
use elg_reactive::{Binding, State, effect, untrack};
use std::any::Any;
use std::cell::Cell;
use std::cmp::Ordering;
use std::rc::Rc;

/// Column sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortOrder {
    #[default]
    Ascending,
    Descending,
}

impl SortOrder {
    /// Returns the opposite direction.
    pub fn toggled(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
}

/// Active sort state: which column index is sorted and in which direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableSort {
    pub column: usize,
    pub order: SortOrder,
}

/// How a [`TableColumn`] sizes horizontally within a [`Table`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TableWidth {
    /// Exact pixel/point width (resizable by the user when resizing is enabled).
    Fixed(f32),
    /// Proportional share of remaining space, with an optional minimum width.
    Flex(f32),
    /// Minimum width that also takes a `1.0` proportional share of remaining space.
    Min(f32),
}

impl Default for TableWidth {
    fn default() -> Self {
        Self::Flex(1.0)
    }
}

/// Comparator function for sorting rows by a column.
type RowComparator<T> = Rc<dyn Fn(&T, &T) -> Ordering>;

/// Cell builder function turning a row reference into a view.
type CellBuilder<T> = Rc<dyn Fn(&T) -> View>;

/// One column specification of a [`Table`].
pub struct TableColumn<T: 'static> {
    title: String,
    width: TableWidth,
    min_width: f32,
    alignment: HorizontalAlignment,
    resizable: bool,
    comparator: Option<RowComparator<T>>,
    cell: CellBuilder<T>,
}

#[crate::dot_helpers]
impl<T: 'static> TableColumn<T> {
    pub fn new<V: IntoView>(title: impl Into<String>, cell: impl Fn(&T) -> V + 'static) -> Self {
        Self {
            title: title.into(),
            width: TableWidth::Flex(1.0),
            min_width: 48.0,
            alignment: HorizontalAlignment::Leading,
            resizable: true,
            comparator: None,
            cell: Rc::new(move |row| cell(row).into_view()),
        }
    }

    /// Sets the initial width rule of this column.
    pub fn width(mut self, width: TableWidth) -> Self {
        self.width = width;

        self
    }

    /// Sets the minimum width when resizing or shrinking (defaults to `48.0`).
    pub fn min_width(mut self, width: impl Number) -> Self {
        let w = width.to_f32();
        self.min_width = if w.is_finite() { w.max(24.0) } else { 48.0 };

        self
    }

    /// Horizontal alignment of header and cell contents within this column.
    pub fn alignment(mut self, alignment: impl Into<HorizontalAlignment>) -> Self {
        self.alignment = alignment.into();

        self
    }

    /// Whether dragging this column's trailing header divider resizes it (default `true`).
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;

        self
    }

    /// Enables clicking this column's header to sort rows using `compare`.
    pub fn sort_by(mut self, compare: impl Fn(&T, &T) -> Ordering + 'static) -> Self {
        self.comparator = Some(Rc::new(compare));

        self
    }
}

struct TableColumnNode<T: 'static> {
    column: TableColumn<T>,
}

impl<T: 'static> ViewNode for TableColumnNode<T> {
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn lower(&self, _context: &LowerContext) -> ElementId {
        throw_usage("TableColumn must be placed directly inside a Table");
    }
}

impl<T: 'static> IntoView for TableColumn<T> {
    fn into_view(self) -> View {
        View::new(TableColumnNode { column: self })
    }
}

/// What a [`TableStyle`] draws a table from: the sticky header bar and the virtualized scrollable
/// body.
#[derive(Clone)]
pub struct TableConfiguration {
    header: View,
    body: View,
}

impl TableConfiguration {
    /// The column header bar with sort indicators and resize handles.
    pub fn header(&self) -> View {
        self.header.clone()
    }

    /// The virtualized scrollable rows body.
    pub fn body(&self) -> View {
        self.body.clone()
    }
}

/// How a table's outer frame and divider look.
pub trait TableStyle: 'static {
    fn make_body(&self, table: TableConfiguration) -> View;
}

crate::environment::define_style_key! {
    any = AnyTableStyle,
    key = TableStyleKey,
    trait = TableStyle,
    name = "elg.table_style",
    default = DefaultTableStyle,
    any_doc = "A style of tables as the environment holds it.",
    key_doc = "The style of the tables below, which is read when a table is made.",
}

/// The style of the tables inside a view.
#[crate::dot_helpers]
pub trait TableExt: IntoView + Sized {
    fn table_style(self, style: impl TableStyle) -> View {
        self.environment::<TableStyleKey>(AnyTableStyle::new(style))
    }
}

impl<V: IntoView> TableExt for V {}

type SelectionApplier = Rc<dyn Fn(View) -> View>;

/// A virtualized multi-column data table with sortable and resizable columns.
pub struct Table<T: Clone + PartialEq + 'static> {
    items: Prop<Vec<T>>,
    key: Rc<dyn Fn(&T) -> ItemKey>,
    columns: Vec<TableColumn<T>>,
    sort: Option<Binding<Option<TableSort>>>,
    selection: Option<SelectionApplier>,
    row_height: Option<f32>,
    show_separators: bool,
}

#[crate::dot_helpers]
impl<T: Clone + PartialEq + 'static> Table<T> {
    pub fn new<K: IntoItemKey>(
        items: impl IntoProp<Vec<T>>,
        id: impl Fn(&T) -> K + 'static,
    ) -> Self {
        Self {
            items: items.into_prop(),
            key: Rc::new(move |item| id(item).into_item_key()),
            columns: Vec::new(),
            sort: None,
            selection: None,
            row_height: None,
            show_separators: true,
        }
    }

    /// Appends a [`TableColumn`].
    pub fn column(mut self, column: TableColumn<T>) -> Self {
        self.columns.push(column);

        self
    }

    /// Extracts [`TableColumn`] children placed in a `Table(...) { ... }` block.
    pub fn columns(mut self, views: impl IntoIterator<Item = View>) -> Self {
        for view in views {
            if let Some(node) = view.downcast_node::<TableColumnNode<T>>() {
                self.columns.push(TableColumn {
                    title: node.column.title.clone(),
                    width: node.column.width,
                    min_width: node.column.min_width,
                    alignment: node.column.alignment,
                    resizable: node.column.resizable,
                    comparator: node.column.comparator.clone(),
                    cell: node.column.cell.clone(),
                });
            } else {
                throw_usage("Table children must be TableColumn views matching its item type");
            }
        }

        self
    }

    /// Binds the active sort column and direction externally.
    pub fn sort(mut self, sort: impl IntoBinding<Option<TableSort>>) -> Self {
        self.sort = Some(sort.into_binding());

        self
    }

    /// Connects row selection (single `State<Option<K>>` or multi `State<BTreeSet<K>>`).
    pub fn selection<S: Selection + Clone + 'static>(mut self, selection: S) -> Self {
        self.selection = Some(Rc::new(move |stack| stack.selection(selection.clone())));

        self
    }

    /// Sets an explicit row height in points; unset sizes rows to their content.
    pub fn row_height(mut self, height: impl Number) -> Self {
        let h = height.to_f32();
        self.row_height = if h.is_finite() && h > 0.0 {
            Some(h)
        } else {
            None
        };

        self
    }

    /// Whether subtle horizontal hairlines are drawn between rows (default `true`).
    pub fn separators(mut self, show: bool) -> Self {
        self.show_separators = show;

        self
    }
}

/// Column sizing specification shared between header and rows.
#[derive(Clone)]
struct ColumnLayoutSpec {
    width: Cell<TableWidth>,
    min_width: Cell<f32>,
    alignment: HorizontalAlignment,
    override_width: State<Option<f32>>,
}

/// Computes concrete pixel widths for each column given `available_width`.
fn resolve_column_widths(specs: &[ColumnLayoutSpec], available_width: f32) -> Vec<f32> {
    let available = if available_width.is_finite() {
        available_width.max(0.0)
    } else {
        0.0
    };
    let mut fixed_total = 0.0_f32;
    let mut flex_total = 0.0_f32;

    for spec in specs {
        let min_width = spec.min_width.get();

        if let Some(w) = spec.override_width.get() {
            fixed_total += w.max(min_width);
        } else {
            match spec.width.get() {
                TableWidth::Fixed(w) => {
                    let w = if w.is_finite() { w } else { min_width };
                    fixed_total += w.max(min_width);
                }
                TableWidth::Flex(weight) => {
                    let w = if weight.is_finite() && weight > 0.0 {
                        weight
                    } else {
                        1.0
                    };
                    flex_total += w;
                }
                TableWidth::Min(_) => {
                    flex_total += 1.0;
                }
            }
        }
    }

    let remaining = (available - fixed_total).max(0.0);
    let mut widths = Vec::with_capacity(specs.len());

    for spec in specs {
        let min_width = spec.min_width.get();
        let w = if let Some(override_w) = spec.override_width.get() {
            override_w.max(min_width)
        } else {
            match spec.width.get() {
                TableWidth::Fixed(w) => {
                    let w = if w.is_finite() { w } else { min_width };
                    w.max(min_width)
                }
                TableWidth::Flex(weight) => {
                    let weight = if weight.is_finite() && weight > 0.0 {
                        weight
                    } else {
                        1.0
                    };
                    let share = if flex_total > 0.0 {
                        remaining * (weight / flex_total)
                    } else {
                        min_width
                    };
                    share.max(min_width)
                }
                TableWidth::Min(min) => {
                    let min = if min.is_finite() {
                        min.max(min_width)
                    } else {
                        min_width
                    };
                    let share = if flex_total > 0.0 {
                        remaining / flex_total
                    } else {
                        min
                    };
                    share.max(min)
                }
            }
        };
        widths.push(w);
    }

    widths
}

/// Arranges one row (either header or data row) strictly according to the shared column widths.
struct TableRowLayout {
    specs: Rc<Vec<ColumnLayoutSpec>>,
    fixed_height: Option<f32>,
}

impl ContainerLayout for TableRowLayout {
    fn same_as(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|o| {
            Rc::ptr_eq(&self.specs, &o.specs) && self.fixed_height == o.fixed_height
        })
    }

    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        children: &[LayoutChild],
    ) -> Size {
        let available = proposal.width.filter(|w| w.is_finite()).unwrap_or(600.0);
        let widths = resolve_column_widths(&self.specs, available);
        let total_w: f32 = widths.iter().sum();

        let height = if let Some(h) = self.fixed_height {
            h
        } else {
            let mut max_h = 28.0_f32;
            for (child, &w) in children.iter().zip(&widths) {
                let s = child.size_that_fits(
                    layout,
                    ProposedSize {
                        width: Some(w),
                        height: None,
                    },
                );
                max_h = max_h.max(s.height);
            }
            max_h
        };

        Size::new(total_w.max(available), height)
    }

    fn place_children(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        _proposal: ProposedSize,
        children: &[LayoutChild],
    ) {
        let widths = resolve_column_widths(&self.specs, bounds.width);
        let mut x = bounds.x;

        for ((child, &w), spec) in children.iter().zip(&widths).zip(self.specs.iter()) {
            let cell_proposal = ProposedSize {
                width: Some(w),
                height: Some(bounds.height),
            };
            let size = child.size_that_fits(layout, cell_proposal);
            let cell_rect = Rect::new(x, bounds.y, w, bounds.height);
            let align = match spec.alignment {
                HorizontalAlignment::Leading => Alignment::LEADING,
                HorizontalAlignment::Center => Alignment::CENTER,
                HorizontalAlignment::Trailing => Alignment::TRAILING,
            };
            let origin = aligned_position_in(cell_rect, size, align, layout.layout_direction());
            child.place(layout, origin, cell_proposal);
            x += w;
        }
    }
}

/// Wraps a `TableRowLayout` container so dragging any column resize grip or updating column
/// width specs invalidates the row's layout reactively.
struct ReactiveTableRow {
    specs: Rc<Vec<ColumnLayoutSpec>>,
    layout_version: State<u64>,
    inner: View,
}

impl ViewNode for ReactiveTableRow {
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = self.inner.lower(context);

        let tree = context.tree().clone();
        let specs = self.specs.clone();
        let layout_version = self.layout_version;
        let first = Cell::new(true);
        effect(move || {
            let _ = layout_version.get();
            for spec in specs.iter() {
                let _ = spec.override_width.get();
            }
            if first.replace(false) {
                return;
            }
            tree.invalidate_layout(id);
        });

        id
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> UpdateOutcome {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<ReactiveTableRow>())
        else {
            return UpdateOutcome::Failed;
        };

        if !Rc::ptr_eq(&self.specs, &old.specs) {
            return UpdateOutcome::Failed;
        }

        self.inner
            .update_outcome(&old.inner, id, depth + 1, context)
    }
}

fn table_row(
    specs: Rc<Vec<ColumnLayoutSpec>>,
    layout_version: State<u64>,
    fixed_height: Option<f32>,
    cells: Vec<View>,
) -> View {
    let inner = container(
        TableRowLayout {
            specs: specs.clone(),
            fixed_height,
        },
        cells,
    );

    View::new(ReactiveTableRow {
        specs,
        layout_version,
        inner,
    })
}

struct HeaderButtonStyle;

impl ButtonStyle for HeaderButtonStyle {
    fn make_body(&self, button: ButtonConfiguration) -> View {
        let state = button.clone();
        let bg = Prop::from_environment(move |environment: &EnvironmentValues| {
            let color = if state.is_pressed() {
                environment.color(ThemeColor::Outline).with_opacity(0.28)
            } else if state.is_hovered() {
                environment.color(ThemeColor::Outline).with_opacity(0.14)
            } else {
                Color::CLEAR
            };
            ShapeStyle::Color(color)
        });

        button
            .label()
            .padding_insets(EdgeInsets::symmetric(10.0, 6.0))
            .frame_flexible(FlexibleFrameOptions {
                max_width: Some(f32::INFINITY),
                max_height: Some(f32::INFINITY),
                ..FlexibleFrameOptions::default()
            })
            .background(bg)
            .pointer_style(PointerStyle::Pointer)
    }
}

impl<T: Clone + PartialEq + 'static> IntoView for Table<T> {
    fn into_view(self) -> View {
        let node = View::new(TableNode {
            items: self.items,
            key: self.key,
            columns: Rc::new(self.columns),
            sort: self.sort,
            selection: self.selection,
            row_height: self.row_height,
            show_separators: self.show_separators,
        });

        with_accessibility(
            node,
            AccessibilitySpec {
                role: Some(AccessRole::List),
                ..AccessibilitySpec::default()
            },
        )
    }
}

struct TableNode<T: Clone + PartialEq + 'static> {
    items: Prop<Vec<T>>,
    key: Rc<dyn Fn(&T) -> ItemKey>,
    columns: Rc<Vec<TableColumn<T>>>,
    sort: Option<Binding<Option<TableSort>>>,
    selection: Option<SelectionApplier>,
    row_height: Option<f32>,
    show_separators: bool,
}

struct TableShared {
    specs: Rc<Vec<ColumnLayoutSpec>>,
    titles: Vec<State<String>>,
    sort: Cell<Binding<Option<TableSort>>>,
    sort_version: State<u64>,
    layout_version: State<u64>,
    rows_slot: ViewSlot,
}

impl TableShared {
    fn sort_get(&self) -> Option<TableSort> {
        self.sort_version.get();
        self.sort.get().get()
    }

    fn sort_set(&self, next: Option<TableSort>) {
        self.sort.get().set(next);
    }
}

impl<T: Clone + PartialEq + 'static> TableNode<T> {
    fn build_stack_view(&self, shared: &Rc<TableShared>) -> View {
        let items = self.items.clone();
        let columns = self.columns.clone();
        let sort_shared = shared.clone();

        // Sort items reactively when a sortable column is active.
        let sorted_items = Prop::from_environment(move |env| {
            let mut rows = items.get(env);
            if let Some(TableSort { column, order }) = sort_shared.sort_get()
                && let Some(col) = columns.get(column)
                && let Some(compare) = &col.comparator
            {
                rows.sort_by(|a, b| {
                    let ord = compare(a, b);
                    match order {
                        SortOrder::Ascending => ord,
                        SortOrder::Descending => ord.reverse(),
                    }
                });
            }
            rows
        });

        let key = self.key.clone();
        let columns = self.columns.clone();
        let row_height = self.row_height;
        let row_specs = shared.specs.clone();
        let layout_version = shared.layout_version;

        let list = ForEach::new(
            sorted_items,
            move |row| (key)(row),
            move |row| {
                let cells: Vec<View> = columns
                    .iter()
                    .map(|col| {
                        (col.cell)(row)
                            .padding_insets(EdgeInsets::symmetric(10.0, 6.0))
                            .clipped()
                    })
                    .collect();

                table_row(row_specs.clone(), layout_version, row_height, cells)
            },
        );

        let mut stack = LazyVStack::new(list).spacing(0.0);
        if self.show_separators {
            stack = stack.separators(StackSeparators::new());
        }

        match &self.selection {
            Some(apply) => apply(stack.into_view()),
            None => stack.into_view(),
        }
    }
}

impl<T: Clone + PartialEq + 'static> ViewNode for TableNode<T> {
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let style = untrack(|| context.environment().get::<TableStyleKey>());
        let sort = self.sort.unwrap_or_else(|| State::new(None).binding());
        let sort_version = State::new(0_u64);
        let layout_version = State::new(0_u64);

        let specs: Rc<Vec<ColumnLayoutSpec>> = Rc::new(
            self.columns
                .iter()
                .map(|col| ColumnLayoutSpec {
                    width: Cell::new(col.width),
                    min_width: Cell::new(col.min_width),
                    alignment: col.alignment,
                    override_width: State::new(None),
                })
                .collect(),
        );
        let titles: Vec<State<String>> = self
            .columns
            .iter()
            .map(|col| State::new(col.title.clone()))
            .collect();

        let rows_slot = ViewSlot::new(View::empty());
        let shared = Rc::new(TableShared {
            specs: specs.clone(),
            titles: titles.clone(),
            sort: Cell::new(sort),
            sort_version,
            layout_version,
            rows_slot: rows_slot.clone(),
        });

        rows_slot.update(&self.build_stack_view(&shared));

        // Build sticky header cells with sort indicator and optional resize grip.
        let mut header_cells = Vec::with_capacity(self.columns.len());
        for (col_idx, (col, spec)) in self.columns.iter().zip(specs.iter()).enumerate() {
            let title_state = titles[col_idx];
            let title = Text::new(Prop::from_fn(move || title_state.get()))
                .into_view()
                .font(Font::platform(12.0, Weight::Semibold))
                .foreground_style(ThemeColor::Secondary);

            let indicator_shared = shared.clone();
            let indicator = Text::new(Prop::from_fn(move || match indicator_shared.sort_get() {
                Some(TableSort { column, order }) if column == col_idx => match order {
                    SortOrder::Ascending => " ▲".to_string(),
                    SortOrder::Descending => " ▼".to_string(),
                },
                _ => String::new(),
            }))
            .into_view()
            .font(Font::platform(10.0, Weight::Medium))
            .foreground_style(ThemeColor::Secondary);

            let label_row = match col.alignment {
                HorizontalAlignment::Trailing => HStack::new()
                    .alignment(VerticalAlignment::Center)
                    .spacing(0.0)
                    .child(Spacer::new())
                    .child(title)
                    .child(indicator)
                    .into_view(),
                HorizontalAlignment::Center => HStack::new()
                    .alignment(VerticalAlignment::Center)
                    .spacing(0.0)
                    .child(Spacer::new())
                    .child(title)
                    .child(indicator)
                    .child(Spacer::new())
                    .into_view(),
                HorizontalAlignment::Leading => HStack::new()
                    .alignment(VerticalAlignment::Center)
                    .spacing(0.0)
                    .child(title)
                    .child(indicator)
                    .child(Spacer::new())
                    .into_view(),
            };

            let cell_body = if col.comparator.is_some() {
                let sort_click = shared.clone();
                Button::new(label_row, move || {
                    let next = match untrack(|| sort_click.sort_get()) {
                        Some(TableSort { column, order }) if column == col_idx => Some(TableSort {
                            column: col_idx,
                            order: order.toggled(),
                        }),
                        _ => Some(TableSort {
                            column: col_idx,
                            order: SortOrder::Ascending,
                        }),
                    };
                    sort_click.sort_set(next);
                })
                .into_view()
                .button_style(HeaderButtonStyle)
            } else {
                label_row
                    .padding_insets(EdgeInsets::symmetric(10.0, 6.0))
                    .frame_flexible(FlexibleFrameOptions {
                        max_width: Some(f32::INFINITY),
                        max_height: Some(f32::INFINITY),
                        ..FlexibleFrameOptions::default()
                    })
            };

            let cell = if col.resizable && col_idx + 1 < self.columns.len() {
                let dragging = State::new(false);
                let start_x = State::new(0.0f32);
                let start_w = State::new(100.0f32);
                let mut touch = AxisDragTracker::default();
                let override_w = spec.override_width;
                let specs_drag = specs.clone();

                let grip = Rectangle
                    .fill(ThemeColor::Outline)
                    .frame(1.0, 16.0)
                    .padding_insets(EdgeInsets::symmetric(3.0, 0.0))
                    .pointer_style(PointerStyle::ResizeHorizontal)
                    .on_pointer(move |event| {
                        let min_w = specs_drag[col_idx].min_width.get();
                        let default_w = match specs_drag[col_idx].width.get() {
                            TableWidth::Fixed(w) | TableWidth::Min(w) if w.is_finite() => {
                                w.max(min_w)
                            }
                            _ => 160.0_f32.max(min_w),
                        };

                        if event.kind == PointerKind::Cancel {
                            touch.cancel();
                            dragging.set(false);
                            return true;
                        }
                        if event.button != PointerButton::Left && event.kind != PointerKind::Move {
                            return false;
                        }
                        match event.kind {
                            PointerKind::Down => {
                                if event.source == elg_platform::PointerSource::Touch {
                                    touch.begin(event.window_location, ());
                                    return true;
                                }
                                dragging.set(true);
                                start_x.set(event.window_location.x);
                                start_w.set(untrack(|| override_w.get()).unwrap_or(default_w));
                                true
                            }
                            PointerKind::Move => {
                                match touch.check_move(event.window_location, DragAxis::Horizontal)
                                {
                                    AxisDragUpdate::Pending => return true,
                                    AxisDragUpdate::Locked(start, ()) => {
                                        dragging.set(true);
                                        start_x.set(start.x);
                                        start_w
                                            .set(untrack(|| override_w.get()).unwrap_or(default_w));
                                    }
                                    AxisDragUpdate::Idle => {}
                                }
                                if !untrack(|| dragging.get()) {
                                    return false;
                                }
                                let delta = event.window_location.x - untrack(|| start_x.get());
                                let next = (untrack(|| start_w.get()) + delta).max(min_w);
                                override_w.set(Some(next));
                                true
                            }
                            PointerKind::Up => {
                                let was_pending = touch.take_pending().is_some();
                                let was_dragging = untrack(|| dragging.get());
                                if was_dragging {
                                    dragging.set(false);
                                }
                                was_dragging || was_pending
                            }
                            _ => false,
                        }
                    });

                HStack::new()
                    .alignment(VerticalAlignment::Center)
                    .spacing(0.0)
                    .child(cell_body)
                    .child(grip)
                    .into_view()
            } else {
                cell_body
            };

            header_cells.push(cell);
        }

        let header = table_row(specs, layout_version, Some(32.0), header_cells)
            .background(ThemeColor::SurfaceRaised);

        let body = ScrollView::new(rows_slot.view())
            .into_view()
            .frame_flexible(FlexibleFrameOptions {
                max_width: Some(f32::INFINITY),
                max_height: Some(f32::INFINITY),
                alignment: Alignment::TOP_LEADING,
                ..FlexibleFrameOptions::default()
            });

        let id = style
            .0
            .make_body(TableConfiguration { header, body })
            .lower(context);

        context.tree().keep_binding(id, "table_shared", shared);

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
            .and_then(|old| old.downcast_ref::<TableNode<T>>())
        else {
            return false;
        };

        if self.columns.len() != old.columns.len()
            || self.sort.is_some() != old.sort.is_some()
            || self.show_separators != old.show_separators
            || self.selection.is_some() != old.selection.is_some()
        {
            return false;
        }

        let columns_compatible = self
            .columns
            .iter()
            .zip(old.columns.iter())
            .all(|(next, prev)| {
                next.resizable == prev.resizable
                    && next.comparator.is_some() == prev.comparator.is_some()
                    && next.alignment == prev.alignment
            });

        if !columns_compatible {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "table_shared")
            .and_then(|entry| entry.downcast::<TableShared>().ok())
        else {
            return false;
        };

        let mut layout_changed = false;

        for ((col, spec), title) in self
            .columns
            .iter()
            .zip(shared.specs.iter())
            .zip(shared.titles.iter())
        {
            if spec.width.replace(col.width) != col.width
                || spec.min_width.replace(col.min_width) != col.min_width
            {
                layout_changed = true;
            }

            if untrack(|| title.get()) != col.title {
                title.set(col.title.clone());
            }
        }

        if layout_changed {
            shared.layout_version.set(shared.layout_version.peek() + 1);
        }

        if let Some(binding) = self.sort {
            shared.sort.set(binding);
            shared.sort_version.set(shared.sort_version.peek() + 1);
        }

        shared.rows_slot.update(&self.build_stack_view(&shared));

        true
    }
}

/// The default table look: a rounded surface frame with a sticky raised header bar, hairline
/// divider, and virtualized scrollable rows.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultTableStyle;

impl TableStyle for DefaultTableStyle {
    fn make_body(&self, table: TableConfiguration) -> View {
        let shape = Shape::rounded_rectangle(8.0);
        let divider = Rectangle
            .fill(ThemeColor::Outline)
            .frame_flexible(FlexibleFrameOptions {
                max_width: Some(f32::INFINITY),
                min_height: Some(1.0),
                max_height: Some(1.0),
                ..FlexibleFrameOptions::default()
            });

        VStack::new()
            .alignment(HorizontalAlignment::Leading)
            .spacing(0.0)
            .child(table.header())
            .child(divider)
            .child(table.body())
            .into_view()
            .clip_shape(shape.clone())
            .background_in(ThemeColor::Surface, shape.clone())
            .overlay(shape.stroke_border(ThemeColor::Outline, 1.0))
    }
}

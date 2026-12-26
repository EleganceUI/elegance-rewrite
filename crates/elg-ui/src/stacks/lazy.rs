//! The lazy stacks: a column or a row of the views of a list, of which only those in or near the
//! visible part of the scroll view around are made. The sizes of the others are estimated from the
//! sizes seen so far.

use crate::controls::control::length_here;
use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::scroll::{ScrollInfo, ScrollInfoKey};
use crate::stacks::section::{PinState, PinnedHeaderElement};
use crate::styles::theme::ThemeColor;
use crate::tree::{Change, ElementId, ElementKind, WeakTreeRef};
use crate::view::foreach::{ForEach, ForEachItem, ItemKey, RowBody};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::log_warning;
use elg_geometry::{
    Axis, CornerRadii, HorizontalAlignment, Point, ProposedSize, Rect, Size, VerticalAlignment,
};
use elg_paint::{Color, ShapeStyle};
use elg_reactive::{effect, on_scope_end, untrack};
use elg_render::display::{Command, RectCommand};
use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// What a row is assumed to be along the stack until one is seen.
const DEFAULT_ESTIMATE: f32 = 44.0;

/// The lines between the items of a lazy stack.
#[derive(Clone, Default)]
pub struct StackSeparators {
    color: Option<Prop<Color>>,
    inset: Option<f32>,
    thickness: Option<f32>,
}

#[crate::dot_helpers]
impl StackSeparators {
    pub fn new() -> Self {
        Self::default()
    }

    /// The colour of the lines, instead of the outline of the theme.
    pub fn color(mut self, color: impl IntoProp<Color>) -> Self {
        self.color = Some(color.into_prop());

        self
    }

    /// Left clear at the leading end of each line.
    pub fn inset(mut self, inset: impl Number) -> Self {
        let inset = inset.to_f32();
        self.inset = Some(inset);

        self
    }

    pub fn thickness(mut self, thickness: impl Number) -> Self {
        let thickness = thickness.to_f32();
        self.thickness = Some(thickness);

        self
    }
}

/// The fraction of the room across a stack that is before an item, for each alignment.
fn fraction_of(alignment: Alignment1) -> f32 {
    match alignment {
        Alignment1::Start => 0.0,
        Alignment1::Middle => 0.5,
        Alignment1::End => 1.0,
    }
}

#[derive(Clone, Copy)]
enum Alignment1 {
    Start,
    Middle,
    End,
}

/// Predicate identifying items whose headers stay pinned at the leading scroll edge.
type PinnedHeaderPredicate = Rc<dyn Fn(&ItemKey) -> bool>;

/// What both lazy stacks are made of.
#[derive(Clone)]
struct LazyStack {
    axis: Axis,
    alignment: Alignment1,
    spacing: Option<f32>,
    separators: Option<StackSeparators>,
    pinned_headers: Option<PinnedHeaderPredicate>,
    list: ForEach,
}

macro_rules! lazy_stack {
    ($name:ident, $axis:expr, $alignment:ty, $doc:literal) => {
        #[doc = $doc]
        pub struct $name(LazyStack);

        #[crate::dot_helpers]
        impl $name {
            /// A stack of the views of the items of `list`.
            pub fn new(list: ForEach) -> Self {
                Self(LazyStack {
                    axis: $axis,
                    alignment: Alignment1::Middle,
                    spacing: None,
                    separators: None,
                    pinned_headers: None,
                    list,
                })
            }

            /// The space between the items; 8 points by default.
            pub fn spacing(mut self, spacing: impl Number) -> Self {
                let spacing = spacing.to_f32();
                self.0.spacing = Some(spacing);

                self
            }

            /// Lines between the items.
            pub fn separators(mut self, separators: StackSeparators) -> Self {
                self.0.separators = Some(separators);

                self
            }

            /// Where an item is in the room across the stack, where it is not as wide.
            pub fn alignment(mut self, alignment: $alignment) -> Self {
                self.0.alignment = alignment.into_alignment();

                self
            }

            /// Pins items whose keys match `is_header` to the leading edge of an enclosing
            /// [`ScrollView`](crate::ScrollView) while their section is in sight, pushing each
            /// header out smoothly when the next matching header approaches.
            pub fn pinned_headers(
                mut self,
                is_header: impl Fn(&ItemKey) -> bool + 'static,
            ) -> Self {
                self.0.pinned_headers = Some(Rc::new(is_header));

                self
            }
        }

        impl IntoView for $name {
            fn into_view(self) -> View {
                View::new(self.0)
            }
        }
    };
}

trait IntoAlignment {
    fn into_alignment(self) -> Alignment1;
}

impl IntoAlignment for HorizontalAlignment {
    fn into_alignment(self) -> Alignment1 {
        match self {
            HorizontalAlignment::Leading => Alignment1::Start,
            HorizontalAlignment::Center => Alignment1::Middle,
            HorizontalAlignment::Trailing => Alignment1::End,
        }
    }
}

impl IntoAlignment for VerticalAlignment {
    fn into_alignment(self) -> Alignment1 {
        match self {
            VerticalAlignment::Top => Alignment1::Start,
            VerticalAlignment::Center => Alignment1::Middle,
            VerticalAlignment::Bottom
            | VerticalAlignment::FirstTextBaseline
            | VerticalAlignment::LastTextBaseline => Alignment1::End,
        }
    }
}

lazy_stack!(
    LazyVStack,
    Axis::Vertical,
    HorizontalAlignment,
    "Like a vertical stack of a list, but only the views of the items in or near the visible part of the scroll view around are made; the sizes of the rest are estimated from those seen. For long lists. Items that scroll far away end with their state. Outside a scroll view every item is made."
);

lazy_stack!(
    LazyHStack,
    Axis::Horizontal,
    VerticalAlignment,
    "Like a horizontal stack of a list, but only the views of the items in or near the visible part of the scroll view around are made; the sizes of the rest are estimated from those seen."
);

/// A row that is made: what its item was, what it is made of, and its optional sticky pin wrapper.
struct Row {
    value: Option<Rc<dyn Any>>,
    body: RowBody,
    pin: Option<(ElementId, Rc<RefCell<PinState>>)>,
}

impl Row {
    /// The element directly attached to the lazy stack holder (`PinnedHeaderElement` when pinned,
    /// or `body.element` otherwise).
    fn slot(&self) -> ElementId {
        self.pin.as_ref().map_or(self.body.element, |(id, _)| *id)
    }
}

/// A row's key: the item's, and which item with that key it is.
type RowKey = (ItemKey, usize);

struct Lazy {
    axis: Axis,
    alignment: f32,
    spacing: f32,
    /// The thickness and the inset of the lines between rows, if there are any.
    separators: Option<(f32, f32)>,
    separator_color: Color,
    pinned_headers: Option<PinnedHeaderPredicate>,
    items: Vec<ForEachItem>,
    /// For each item, how many before it have the same key.
    occurrences: Vec<usize>,
    reported_duplicate: bool,
    rows: BTreeMap<RowKey, Row>,
    /// The sizes along the stack, by key, kept while the key is in the list.
    sizes: BTreeMap<ItemKey, f32>,
    /// The same by place in the list, -1 for what has not been measured.
    known: Vec<f32>,
    known_sum: f64,
    known_count: usize,
    /// The items that are in the window of the last arrangement, which are to be made.
    window: BTreeSet<usize>,
    /// The rows that are made and in the window, in order, as last placed: `(index, slot, pinned)`.
    shown: Vec<(usize, ElementId, bool)>,
    /// The first item in sight at the last arrangement and where it was then.
    anchor: Option<(ItemKey, f32)>,
    info: Option<Rc<dyn ScrollInfo>>,
    holder: Option<ElementId>,
    tree: Option<WeakTreeRef>,
    context: Option<LowerContext>,
}

type Shared = Rc<RefCell<Lazy>>;

impl Lazy {
    fn estimate(&self) -> f32 {
        if self.known_count == 0 {
            DEFAULT_ESTIMATE
        } else {
            (self.known_sum / self.known_count as f64) as f32
        }
    }

    fn size_at(&self, index: usize, estimate: f32) -> f32 {
        let known = self.known.get(index).copied().unwrap_or(-1.0);

        if known >= 0.0 { known } else { estimate }
    }

    fn set_size(&mut self, index: usize, size: f32) {
        if self.known[index] >= 0.0 {
            self.known_sum -= f64::from(self.known[index]);
        } else {
            self.known_count += 1;
        }

        self.known[index] = size;
        self.known_sum += f64::from(size);
        self.sizes.insert(self.items[index].key.clone(), size);
    }

    fn main_of(&self, size: Size) -> f32 {
        if self.axis == Axis::Vertical {
            size.height
        } else {
            size.width
        }
    }

    fn cross_of(&self, size: Size) -> f32 {
        if self.axis == Axis::Vertical {
            size.width
        } else {
            size.height
        }
    }

    /// Items get the size across and are free along the stack.
    fn item_proposal(&self, cross: Option<f32>) -> ProposedSize {
        if self.axis == Axis::Vertical {
            ProposedSize {
                width: cross,
                height: None,
            }
        } else {
            ProposedSize {
                width: None,
                height: cross,
            }
        }
    }

    /// Takes the items of the list without holding `shared` borrowed across user code or tree edits.
    /// Rows whose key is gone end, rows whose item changed update in place or rebuild keeping
    /// `KeptStates`, and duplicate-key occurrences beyond the first are rebuilt.
    fn set_items(shared: &Shared, items: Vec<ForEachItem>, force_update: bool) {
        let mut first_with_key: BTreeMap<ItemKey, usize> = BTreeMap::new();
        let mut occurrences = vec![0; items.len()];
        let mut seen: BTreeMap<ItemKey, usize> = BTreeMap::new();

        for (index, item) in items.iter().enumerate() {
            first_with_key.entry(item.key.clone()).or_insert(index);

            let count = seen.entry(item.key.clone()).or_insert(0);

            occurrences[index] = *count;
            *count += 1;
        }

        let (tree, holder, context, old_rows, warn_duplicate, pinned_pred, info, axis) = {
            let mut lazy = shared.borrow_mut();
            let warn = seen.len() != items.len() && !lazy.reported_duplicate;

            if warn {
                lazy.reported_duplicate = true;
            }

            (
                lazy.tree.as_ref().and_then(WeakTreeRef::upgrade),
                lazy.holder,
                lazy.context.clone(),
                std::mem::take(&mut lazy.rows),
                warn,
                lazy.pinned_headers.clone(),
                lazy.info.clone(),
                lazy.axis,
            )
        };

        if warn_duplicate {
            log_warning(
                "ForEach has duplicate keys; items with a repeated key are rebuilt on every change",
            );
        }

        // Update, rebuild, or drop rows with `shared` unborrowed so user item views or scope
        // cleanups cannot panic on re-entrant borrows.
        let mut kept_rows: BTreeMap<RowKey, Row> = BTreeMap::new();

        for ((key, occurrence), mut row) in old_rows {
            let item = first_with_key.get(&key).map(|&index| &items[index]);
            let wants_pin = pinned_pred.as_ref().is_some_and(|pred| pred(&key));
            let same_pin = row.pin.is_some() == wants_pin;

            match (item, &context) {
                (Some(item), Some(context)) if occurrence == 0 && same_pin => {
                    match row
                        .body
                        .follow_with(&row.value, item, context, force_update)
                    {
                        Some(built) => {
                            let new_body = row.body.again(built, context);
                            let old_element = row.body.element;
                            let new_element = new_body.element;

                            drop(row.body);

                            let parent = row.pin.as_ref().map(|(id, _)| *id).or(holder);

                            if let (Some(tree), Some(parent)) = (&tree, parent) {
                                if tree.parent(old_element) == Some(parent) {
                                    tree.replace_child(parent, old_element, new_element);
                                } else {
                                    tree.attach(parent, new_element);
                                    tree.remove(old_element);
                                }
                            }

                            kept_rows.insert(
                                (key, occurrence),
                                Row {
                                    value: item.value.clone(),
                                    body: new_body,
                                    pin: row.pin,
                                },
                            );
                        }
                        None => {
                            row.value = item.value.clone();
                            kept_rows.insert((key, occurrence), row);
                        }
                    }
                }
                (Some(item), Some(context)) if occurrence == 0 => {
                    // Pinned status changed: rebuild into the appropriate slot wrapper.
                    let old_slot = row.slot();

                    drop(row.body);

                    if let Some(tree) = &tree {
                        tree.remove(old_slot);
                    }

                    let body = RowBody::make(item, context);
                    let pin = if wants_pin {
                        if let Some(tree) = &tree {
                            let state =
                                Rc::new(RefCell::new(PinState::new(info.clone(), axis, true)));
                            let wrapper = tree.insert(PinnedHeaderElement { pin: state.clone() });

                            tree.attach(wrapper, body.element);

                            if let Some(holder) = holder {
                                tree.attach(holder, wrapper);
                            }

                            Some((wrapper, state))
                        } else {
                            None
                        }
                    } else {
                        if let (Some(tree), Some(holder)) = (&tree, holder) {
                            tree.attach(holder, body.element);
                        }

                        None
                    };

                    kept_rows.insert(
                        (key, occurrence),
                        Row {
                            value: item.value.clone(),
                            body,
                            pin,
                        },
                    );
                }
                _ => {
                    let slot = row.slot();

                    drop(row.body);

                    if let Some(tree) = &tree {
                        tree.remove(slot);
                    }
                }
            }
        }

        let holder = {
            let mut lazy = shared.borrow_mut();

            lazy.rows.extend(kept_rows);

            // The size of an item that went is forgotten, whether its row was made or not.
            lazy.sizes.retain(|key, _| first_with_key.contains_key(key));

            // The sizes that are known, by place in the list.
            lazy.known = vec![-1.0; items.len()];
            lazy.known_sum = 0.0;
            lazy.known_count = 0;

            for (index, item) in items.iter().enumerate() {
                if let Some(size) = lazy.sizes.get(&item.key).copied() {
                    lazy.known[index] = size;
                    lazy.known_sum += f64::from(size);
                    lazy.known_count += 1;
                }
            }

            // Keep surviving rows in `shown` so unconstrained cross-axis `measure` does not collapse to 0.
            let mut shown: Vec<(usize, ElementId, bool)> = Vec::new();

            for (index, item) in items.iter().enumerate() {
                let key = (item.key.clone(), occurrences[index]);

                if let Some(row) = lazy.rows.get(&key) {
                    shown.push((index, row.slot(), row.pin.is_some()));
                }
            }

            lazy.items = items;
            lazy.occurrences = occurrences;
            lazy.shown = shown;
            lazy.holder
        };

        if let (Some(tree), Some(holder)) = (&tree, holder) {
            tree.invalidate_layout(holder);
        }
    }

    /// Makes the rows of the window that are not made, and ends those that are out of it. Outside a
    /// layout, as making views changes the tree, and without holding `shared` borrowed across user
    /// item construction or scope disposal.
    fn sync(shared: &Shared) {
        let (tree, holder, context, gone_rows, to_make, pinned_pred, info, axis) = {
            let mut lazy = shared.borrow_mut();
            let (Some(tree), Some(holder), Some(context)) = (
                lazy.tree.as_ref().and_then(WeakTreeRef::upgrade),
                lazy.holder,
                lazy.context.clone(),
            ) else {
                return;
            };

            let wanted: BTreeSet<RowKey> = lazy
                .window
                .iter()
                .filter(|index| **index < lazy.items.len())
                .map(|index| (lazy.items[*index].key.clone(), lazy.occurrences[*index]))
                .collect();

            let gone_keys: Vec<RowKey> = lazy
                .rows
                .keys()
                .filter(|key| !wanted.contains(*key))
                .cloned()
                .collect();
            let mut gone_rows = Vec::with_capacity(gone_keys.len());

            for key in gone_keys {
                if let Some(row) = lazy.rows.remove(&key) {
                    gone_rows.push(row);
                }
            }

            let mut to_make: Vec<(RowKey, ForEachItem)> = Vec::new();

            for &index in &lazy.window {
                let Some(item) = lazy.items.get(index) else {
                    continue;
                };
                let key = (item.key.clone(), lazy.occurrences[index]);

                if !lazy.rows.contains_key(&key) {
                    to_make.push((key, item.clone()));
                }
            }

            (
                tree,
                holder,
                context,
                gone_rows,
                to_make,
                lazy.pinned_headers.clone(),
                lazy.info.clone(),
                lazy.axis,
            )
        };

        for row in gone_rows {
            let slot = row.slot();

            drop(row.body);
            tree.remove(slot);
        }

        let mut made: Vec<(RowKey, Row)> = Vec::with_capacity(to_make.len());

        for (key, item) in to_make {
            let body = RowBody::make(&item, &context);
            let is_pinned = pinned_pred.as_ref().is_some_and(|pred| pred(&key.0));
            let pin = if is_pinned {
                let state = Rc::new(RefCell::new(PinState::new(info.clone(), axis, true)));
                let wrapper = tree.insert(PinnedHeaderElement { pin: state.clone() });

                tree.attach(wrapper, body.element);
                tree.attach(holder, wrapper);

                Some((wrapper, state))
            } else {
                tree.attach(holder, body.element);

                None
            };

            made.push((
                key,
                Row {
                    value: item.value.clone(),
                    body,
                    pin,
                },
            ));
        }

        let (order, discarded) = {
            let mut lazy = shared.borrow_mut();
            let mut discarded: Vec<Row> = Vec::new();

            for (key, row) in made {
                if let Some(replaced) = lazy.rows.insert(key, row) {
                    discarded.push(replaced);
                }
            }

            // In the order of the list.
            let order: Vec<ElementId> = lazy
                .window
                .iter()
                .filter(|index| **index < lazy.items.len())
                .filter_map(|index| {
                    let key = (lazy.items[*index].key.clone(), lazy.occurrences[*index]);

                    lazy.rows.get(&key).map(Row::slot)
                })
                .collect();

            (order, discarded)
        };

        for row in discarded {
            let slot = row.slot();

            drop(row.body);
            tree.remove(slot);
        }

        tree.set_child_order(holder, &order);
        tree.invalidate_layout(holder);
    }
}

struct LazyItemsShared {
    raw_items: RefCell<crate::view::foreach::Items>,
    states: RefCell<Option<Rc<dyn std::any::Any>>>,
    signal_type: Option<std::any::TypeId>,
    rows: Option<Rc<crate::controls::row_selection::RowSelection>>,
    environment: RefCell<crate::environment::EnvironmentValues>,
    force_update: std::cell::Cell<bool>,
    swapped: elg_reactive::State<u64>,
}

impl LazyStack {
    fn separator_metrics(&self) -> Option<(f32, f32)> {
        self.separators.as_ref().map(|separators| {
            (
                separators
                    .thickness
                    .unwrap_or_else(|| length_here("classic.size.stack_separator.thickness")),
                separators
                    .inset
                    .unwrap_or_else(|| length_here("classic.inset.stack_separator")),
            )
        })
    }

    fn separator_color_prop(&self) -> Prop<Color> {
        match &self.separators {
            Some(separators) => separators
                .color
                .clone()
                .unwrap_or_else(|| ThemeColor::Outline.into_prop()),
            None => Prop::Value(Color::CLEAR),
        }
    }
}

impl ViewNode for LazyStack {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let (mounted, states) = self.list.mount_items_with(None);
        let claimed_rows = context.rows().cloned();
        let row_context = context.with_rows(None);
        let spacing = self.spacing.unwrap_or(crate::layout::DEFAULT_STACK_SPACING);
        // Read where the stack is made, where the tokens are.
        let separators = self.separator_metrics();
        let lazy: Shared = Rc::new(RefCell::new(Lazy {
            axis: self.axis,
            alignment: fraction_of(self.alignment),
            spacing,
            separators,
            separator_color: Color::CLEAR,
            pinned_headers: self.pinned_headers.clone(),
            items: Vec::new(),
            occurrences: Vec::new(),
            reported_duplicate: false,
            rows: BTreeMap::new(),
            sizes: BTreeMap::new(),
            known: Vec::new(),
            known_sum: 0.0,
            known_count: 0,
            window: BTreeSet::new(),
            shown: Vec::new(),
            anchor: None,
            info: untrack(|| row_context.environment().get::<ScrollInfoKey>()),
            holder: None,
            tree: Some(row_context.tree().downgrade()),
            context: Some(row_context.with_spacer_axis(None)),
        }));
        let id = row_context
            .tree()
            .insert(LazyElement { lazy: lazy.clone() });

        lazy.borrow_mut().holder = Some(id);

        if let Some(info) = lazy.borrow().info.clone() {
            info.watch(id);
        }

        // Making and ending rows is done outside the layouts that ask for it.
        let weak = Rc::downgrade(&lazy);

        row_context.tree().register_sync(
            id,
            Rc::new(move || {
                if let Some(lazy) = weak.upgrade() {
                    Lazy::sync(&lazy);
                }
            }),
        );

        row_context.bind_as(
            id,
            "separator_color",
            self.separator_color_prop(),
            |element: &mut LazyElement, color| {
                element.lazy.borrow_mut().separator_color = color;

                Change::Paint
            },
        );

        let shared = Rc::new(LazyItemsShared {
            raw_items: RefCell::new(mounted),
            states: RefCell::new(states),
            signal_type: self.list.signal_type(),
            rows: claimed_rows.clone(),
            environment: RefCell::new(row_context.environment().clone()),
            force_update: std::cell::Cell::new(false),
            swapped: elg_reactive::State::new(0),
        });

        row_context
            .tree()
            .keep_binding(id, "lazy_items", shared.clone());

        let dynamic_items: crate::view::foreach::Items = {
            let shared = shared.clone();

            Rc::new(move |environment| {
                let producer = shared.raw_items.borrow().clone();

                producer(environment)
            })
        };
        // The first list to take the selection of rows has them; what is inside its rows does not.
        let items = match &claimed_rows {
            Some(rows) => rows.claim(&dynamic_items, Some(self.axis)),
            None => dynamic_items,
        };

        // Reading the items subscribes this effect; making the views of the rows does not.
        let target = lazy.clone();

        effect(move || {
            shared.swapped.get();

            let env = shared.environment.borrow().clone();
            let list = items(&env);
            let force = shared.force_update.replace(false);

            untrack(|| Lazy::set_items(&target, list, force));
        });

        on_scope_end(move || {
            let (rows, info) = {
                let mut lazy = lazy.borrow_mut();

                (
                    std::mem::take(&mut lazy.rows)
                        .into_values()
                        .collect::<Vec<Row>>(),
                    lazy.info.clone(),
                )
            };

            if let Some(info) = info {
                info.unwatch(id);
            }

            for row in rows {
                drop(row.body);
            }
        });

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<LazyStack>()) else {
            return false;
        };

        if self.axis != old.axis {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "lazy_items")
            .and_then(|shared| shared.downcast::<LazyItemsShared>().ok())
        else {
            return false;
        };

        if shared.signal_type != self.list.signal_type() {
            return false;
        }

        let same_rows = match (&shared.rows, context.rows()) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };

        if !same_rows {
            return false;
        }

        let Some(lazy) = context
            .tree()
            .with_kind_mut(id, |element: &mut LazyElement| element.lazy.clone())
        else {
            return false;
        };

        let row_context = context.with_rows(None);
        let spacing = self.spacing.unwrap_or(crate::layout::DEFAULT_STACK_SPACING);
        let alignment = fraction_of(self.alignment);
        let separators = self.separator_metrics();
        let new_info = untrack(|| row_context.environment().get::<ScrollInfoKey>());

        let (layout_changed, paint_changed, old_info, switch_info) = {
            let mut l = lazy.borrow_mut();
            let layout_changed = l.spacing.to_bits() != spacing.to_bits()
                || l.alignment.to_bits() != alignment.to_bits()
                || l.separators.map(|(t, _)| t.to_bits()) != separators.map(|(t, _)| t.to_bits())
                || l.pinned_headers.is_some() != self.pinned_headers.is_some();
            let paint_changed = l.separators != separators;

            l.spacing = spacing;
            l.alignment = alignment;
            l.separators = separators;
            l.pinned_headers = self.pinned_headers.clone();
            l.context = Some(row_context.with_spacer_axis(None));

            let same_info = match (&l.info, &new_info) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            let old_info = if !same_info {
                for row in l.rows.values() {
                    if let Some((_, pin)) = &row.pin {
                        pin.borrow_mut().info = new_info.clone();
                    }
                }

                std::mem::replace(&mut l.info, new_info.clone())
            } else {
                None
            };

            (layout_changed, paint_changed, old_info, !same_info)
        };

        if switch_info {
            if let Some(old_info) = old_info {
                old_info.unwatch(id);
            }
            if let Some(new_info) = new_info {
                new_info.watch(id);
            }
        }

        if layout_changed {
            row_context.tree().invalidate_layout(id);
        } else if paint_changed {
            row_context.tree().invalidate_paint(id);
        }

        if !row_context.rebind::<LazyElement, Color>(
            id,
            "separator_color",
            self.separator_color_prop(),
        ) {
            return false;
        }

        let reused = shared.states.borrow().clone();
        let (next_items, next_states) = self.list.mount_items_with(reused.as_ref());

        *shared.raw_items.borrow_mut() = next_items;
        *shared.states.borrow_mut() = next_states;
        *shared.environment.borrow_mut() = row_context.environment().clone();
        shared.force_update.set(true);
        shared.swapped.set(shared.swapped.peek() + 1);

        true
    }
}

struct LazyElement {
    lazy: Shared,
}

impl ElementKind for LazyElement {
    fn name(&self) -> &'static str {
        "LazyStack"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let lazy = self.lazy.borrow();
        out.badges.stack = true;
        out.metrics.guide = Some(crate::accessibility::inspect::LayoutGuideKind::Stack {
            axis: lazy.axis,
            spacing: lazy.spacing,
        });
        out.detail = format!("{} items ({} mounted)", lazy.items.len(), lazy.rows.len());
        out.property(
            "axis",
            if lazy.axis == Axis::Vertical {
                "vertical"
            } else {
                "horizontal"
            },
        );
        out.property("spacing", format!("{:.1}", lazy.spacing));
        out.property("items", lazy.items.len());
        out.property("mounted rows", lazy.rows.len());
    }

    fn measure(&mut self, layout: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        let lazy = self.lazy.borrow();
        let cross = if lazy.axis == Axis::Vertical {
            proposal.width
        } else {
            proposal.height
        };
        let estimate = lazy.estimate();
        let count = lazy.items.len();

        // In double: summed in float, thousands of rows drift by a row.
        let mut main = lazy.known_sum + f64::from(estimate) * (count - lazy.known_count) as f64;

        if count > 1 {
            main += f64::from(lazy.spacing) * (count - 1) as f64;
        }

        // Across: what is offered, and else the widest row that is made.
        let across = match cross.filter(|c| c.is_finite()) {
            Some(cross) => cross,
            None => lazy
                .rows
                .values()
                .map(|row| {
                    lazy.cross_of(layout.size_that_fits(row.slot(), lazy.item_proposal(None)))
                })
                .fold(0.0, f32::max),
        };
        let length = main as f32;

        if lazy.axis == Axis::Vertical {
            Size::new(across, length)
        } else {
            Size::new(length, across)
        }
    }

    fn arrange(&mut self, layout: &mut Layout<'_>, id: ElementId, bounds: Rect, _: ProposedSize) {
        let mut lazy = self.lazy.borrow_mut();
        let vertical = lazy.axis == Axis::Vertical;
        let cross = if vertical {
            bounds.width
        } else {
            bounds.height
        };
        let proposal = lazy.item_proposal(Some(cross));

        // The part that shows, with half a viewport each way, so that items are made before they
        // scroll in. Outside a scroll view, all of it.
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut visible_start = None;

        if let Some(info) = &lazy.info {
            let visible = info.visible_rect();
            let (start, length) = if vertical {
                (visible.y - bounds.y, visible.height)
            } else {
                (visible.x - bounds.x, visible.width)
            };

            low = f64::from(start - length / 2.0);
            high = f64::from(start + length * 1.5);
            visible_start = Some(start);
        }

        struct Placement {
            element: ElementId,
            position: f32,
            size: f32,
            cross_offset: f32,
            index: usize,
            pinned: bool,
        }

        // Cap zero-advance unmeasured items inside a scroll view so an empty-row list does not
        // materialize every item at position 0.
        const MAX_ZERO_WINDOW: usize = 256;

        let in_scroll = lazy.info.is_some();
        let estimate = lazy.estimate();

        // Pre-identify the active pinned header (if any) so it stays materialized even after
        // scrolling past the normal half-viewport buffer.
        let active_sticky = if let (Some(pred), Some(start)) = (&lazy.pinned_headers, visible_start)
        {
            let mut active = None;
            let mut scan = 0.0_f64;

            for index in 0..lazy.items.len() {
                if pred(&lazy.items[index].key) && scan <= f64::from(start) {
                    active = Some(index);
                }

                scan += f64::from(lazy.size_at(index, estimate) + lazy.spacing);
            }

            active
        } else {
            None
        };

        let mut placements: Vec<Placement> = Vec::new();
        let mut window: BTreeSet<usize> = BTreeSet::new();
        let mut sticky_positions: Vec<(usize, f32)> = Vec::new();
        let mut anchor_now = None;
        let mut size_changed = false;
        let mut zero_run = 0_usize;
        let mut position = 0.0_f64;

        for index in 0..lazy.items.len() {
            let mut size = lazy.size_at(index, estimate);
            let is_sticky = lazy
                .pinned_headers
                .as_ref()
                .is_some_and(|pred| pred(&lazy.items[index].key));

            if is_sticky {
                sticky_positions.push((index, position as f32));
            }

            let in_window = (position + f64::from(size) >= low && position <= high)
                || Some(index) == active_sticky;

            if in_window {
                let zero_step = size + lazy.spacing <= 0.0;

                if Some(index) == active_sticky
                    || !(in_scroll && zero_step && zero_run >= MAX_ZERO_WINDOW)
                {
                    window.insert(index);

                    if zero_step {
                        zero_run += 1;
                    } else {
                        zero_run = 0;
                    }

                    let key = (lazy.items[index].key.clone(), lazy.occurrences[index]);

                    if let Some((element, pinned)) = lazy
                        .rows
                        .get(&key)
                        .map(|row| (row.slot(), row.pin.is_some()))
                    {
                        let actual = layout.size_that_fits(element, proposal);
                        let along = lazy.main_of(actual);

                        if lazy.known[index] < 0.0 || (lazy.known[index] - along).abs() > 0.01 {
                            lazy.set_size(index, along);

                            size_changed = true;
                        }

                        size = along;

                        placements.push(Placement {
                            element,
                            position: position as f32,
                            size,
                            cross_offset: (cross - lazy.cross_of(actual)) * lazy.alignment,
                            index,
                            pinned,
                        });
                    }
                }
            }

            if lazy
                .anchor
                .as_ref()
                .is_some_and(|(key, _)| *key == lazy.items[index].key)
            {
                anchor_now = Some(position as f32);
            }

            position += f64::from(size + lazy.spacing);
        }

        let total_main = if lazy.items.is_empty() {
            0.0
        } else {
            (position - f64::from(lazy.spacing)).max(0.0) as f32
        };

        // Scroll anchoring: items above the first one in sight changed size, or were inserted, so
        // the scroll view moves by as much and nothing that shows jumps: the rows are placed where
        // they are in the stack, and the view draws them moved by its offset.
        let mut shifted = false;

        if let (Some((_, before)), Some(now), Some(info)) =
            (&lazy.anchor, anchor_now, lazy.info.clone())
            && now != *before
        {
            let delta = now - *before;

            if info.anchor_shift(lazy.axis, delta) {
                shifted = true;
                low += f64::from(delta);
                high += f64::from(delta);

                if let Some(start) = &mut visible_start {
                    *start += delta;
                }

                // Recompute the desired window for the shifted visible range so rows entering
                // after the shift are materialized and leaving rows are retired.
                window.clear();
                let shifted_estimate = lazy.estimate();
                let mut shifted_pos = 0.0_f64;
                let mut shifted_zero = 0_usize;
                let mut shifted_active_sticky = None;

                for index in 0..lazy.items.len() {
                    let size = lazy.size_at(index, shifted_estimate);

                    if let (Some(pred), Some(start)) = (&lazy.pinned_headers, visible_start)
                        && pred(&lazy.items[index].key)
                        && shifted_pos <= f64::from(start)
                    {
                        shifted_active_sticky = Some(index);
                    }

                    if shifted_pos + f64::from(size) >= low && shifted_pos <= high {
                        let zero_step = size + lazy.spacing <= 0.0;

                        if !(in_scroll && zero_step && shifted_zero >= MAX_ZERO_WINDOW) {
                            window.insert(index);

                            if zero_step {
                                shifted_zero += 1;
                            } else {
                                shifted_zero = 0;
                            }
                        }
                    }

                    shifted_pos += f64::from(size + lazy.spacing);
                }

                if let Some(sticky) = shifted_active_sticky {
                    window.insert(sticky);
                }
            }
        }

        lazy.anchor = None;
        lazy.shown.clear();

        let bounds_origin = if vertical { bounds.y } else { bounds.x };

        for placed in &placements {
            let at = placed.position;
            let point = if vertical {
                Point::new(bounds.x + placed.cross_offset, bounds.y + at)
            } else {
                Point::new(bounds.x + at, bounds.y + placed.cross_offset)
            };

            layout.place(placed.element, point, proposal);
            lazy.shown
                .push((placed.index, placed.element, placed.pinned));

            if placed.pinned {
                let key = (
                    lazy.items[placed.index].key.clone(),
                    lazy.occurrences[placed.index],
                );
                let next_end = sticky_positions
                    .iter()
                    .find(|(sticky_idx, _)| *sticky_idx > placed.index)
                    .map_or(total_main, |(_, pos)| *pos);

                if let Some(Some((_, pin))) = lazy.rows.get(&key).map(|row| &row.pin) {
                    let mut state = pin.borrow_mut();

                    state.info = lazy.info.clone();
                    state.axis = lazy.axis;
                    state.pinned = true;
                    state.header_origin = bounds_origin + placed.position;
                    state.header_size = placed.size;
                    state.section_end = bounds_origin + next_end;
                }
            }

            // The new anchor: the first row that reaches into what shows.
            if lazy.anchor.is_none()
                && let Some(start) = visible_start
                && placed.position + placed.size > start
            {
                lazy.anchor = Some((lazy.items[placed.index].key.clone(), placed.position));
            }
        }

        // The rows that are made and the rows that should be are not the same: some are made, some
        // end, outside this layout.
        let changed = lazy.rows.len() != window.len()
            || window.iter().any(|&index| {
                !lazy
                    .rows
                    .contains_key(&(lazy.items[index].key.clone(), lazy.occurrences[index]))
            });

        lazy.window = window;

        if changed || size_changed || shifted {
            layout.request_sync(id);
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let lazy = self.lazy.borrow();

        for (_, element, pinned) in &lazy.shown {
            if !*pinned {
                layout.paint(*element, list);
            }
        }

        if let Some((thickness, inset)) = lazy.separators {
            let bounds = layout.frame_of(id);

            // In the middle of the space after each item but the last, across the stack.
            for (index, element, _) in &lazy.shown {
                if index + 1 >= lazy.items.len() {
                    continue;
                }

                let item = layout.frame_of(*element);
                let line = if lazy.axis == Axis::Vertical {
                    Rect::new(
                        bounds.x + inset,
                        item.max_y() + lazy.spacing / 2.0 - thickness / 2.0,
                        bounds.width - inset,
                        thickness,
                    )
                } else {
                    Rect::new(
                        item.max_x() + lazy.spacing / 2.0 - thickness / 2.0,
                        bounds.y + inset,
                        thickness,
                        bounds.height - inset,
                    )
                };

                list.commands.push(Command::Rect(RectCommand {
                    rect: line,
                    radii: CornerRadii::all(0.0),
                    fill: ShapeStyle::Color(lazy.separator_color),
                    border: Color::CLEAR,
                    border_width: 0.0,
                }));
            }
        }

        // Pinned headers draw last so they stay in front of scrolling rows and separators.
        for (_, element, pinned) in &lazy.shown {
            if *pinned {
                layout.paint(*element, list);
            }
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        _: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        let (pinned, regular): (Vec<ElementId>, Vec<ElementId>) = {
            let lazy = self.lazy.borrow();
            let pinned = lazy
                .shown
                .iter()
                .rev()
                .filter(|(_, _, is_pinned)| *is_pinned)
                .map(|(_, element, _)| *element)
                .collect();
            let regular = lazy
                .shown
                .iter()
                .rev()
                .filter(|(_, _, is_pinned)| !*is_pinned)
                .map(|(_, element, _)| *element)
                .collect();

            (pinned, regular)
        };

        // Pinned headers sit in front of scrolling content, so they receive hits first.
        pinned
            .into_iter()
            .chain(regular)
            .any(|element| layout.hit_test(element, point, path))
    }

    fn item_offset(&self, key: &ItemKey) -> Option<(Axis, f32)> {
        let lazy = self.lazy.borrow();
        let estimate = lazy.estimate();
        let mut position = 0.0_f64;

        for (index, item) in lazy.items.iter().enumerate() {
            if item.key == *key {
                return Some((lazy.axis, position as f32));
            }

            position += f64::from(lazy.size_at(index, estimate) + lazy.spacing);
        }

        None
    }

    fn snap_nearest(
        &self,
        axis: Axis,
        local_projected: f32,
        local_current: f32,
        step_dir: i8,
    ) -> Option<f32> {
        let lazy = self.lazy.borrow();

        if axis != lazy.axis || lazy.items.is_empty() {
            return None;
        }

        let estimate = lazy.estimate();
        let mut position = 0.0_f64;
        let mut best = 0.0_f32;
        let mut best_dist = f32::INFINITY;
        let mut next_after: Option<f32> = None;
        let mut prev_before: Option<f32> = None;

        for index in 0..lazy.items.len() {
            let pos = position as f32;
            let dist = (pos - local_projected).abs();

            if dist < best_dist {
                best_dist = dist;
                best = pos;
            }

            if pos > local_current + 0.5 {
                next_after = Some(next_after.map_or(pos, |current| current.min(pos)));
            }

            if pos < local_current - 0.5 {
                prev_before = Some(prev_before.map_or(pos, |current| current.max(pos)));
            }

            position += f64::from(lazy.size_at(index, estimate) + lazy.spacing);
        }

        if step_dir > 0 && best <= local_current + 0.5 {
            return Some(next_after.unwrap_or(best));
        }

        if step_dir < 0 && best >= local_current - 0.5 {
            return Some(prev_before.unwrap_or(best));
        }

        Some(best)
    }
}

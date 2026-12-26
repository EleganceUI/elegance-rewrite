//! Rows of a stack over a `ForEach` that can be selected: by the pointer and by the keyboard, by
//! their keys in the list, drawn by a style.

use crate::accessibility::{AccessRole, AccessibilitySpec, with_accessibility};
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::events::callback;
use crate::events::event_element::{DisabledKey, InControlKey, handled_then, handler_ref};
use crate::events::focus::{FocusKey, FocusManager};
use crate::events::{
    EventHandler, EventResult, HoverDelay, KeyEvent, KeyKind, PointerEvent, PointerKind,
};
use crate::graphics::decoration::DecorationExt;
use crate::graphics::shapes::Shape;
use crate::layout::modifiers::{FlexibleFrameOptions, ViewExt};
use crate::styles::theme::{ForegroundKey, ThemeColor, TintKey};
use crate::text::font::FontExt;
use crate::tree::{ElementId, WeakTreeRef};
use crate::view::foreach::{ForEachItem, IntoItemKey, ItemKey, Items};
use crate::view::update::{UpdateOutcome, ViewSlot, update_only_child, watch_owned_children};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::log_warning;
use elg_geometry::{Alignment, Axis, EdgeInsets, Rect};
use elg_paint::{Color, ShapeStyle};
use elg_platform::{Key, Modifiers, PointerButton, PointerSource, primary_modifier};
use elg_reactive::{Binding, Computed, State, on_scope_end, untrack};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

/// What can be the key of a selectable row: what keys a `ForEach`, and can be made from the key
/// again.
pub trait SelectionKey: IntoItemKey + Clone + Ord + 'static {
    /// The key that `key` is, if it is one of this type.
    fn from_item_key(key: &ItemKey) -> Option<Self>;
}

macro_rules! number_selection_keys {
    ($($number:ty),*) => {$(
        impl SelectionKey for $number {
            fn from_item_key(key: &ItemKey) -> Option<Self> {
                match key {
                    ItemKey::Number(number) => Some(*number as $number),
                    ItemKey::Text(_) => None,
                }
            }
        }
    )*};
}

number_selection_keys!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl SelectionKey for String {
    fn from_item_key(key: &ItemKey) -> Option<Self> {
        match key {
            ItemKey::Text(text) => Some(text.clone()),
            ItemKey::Number(number) => Some(number.to_string()),
        }
    }
}

/// What holds which rows are selected: the key of one row or none, or a set of keys.
pub trait Selection: Clone + 'static {
    type Key: SelectionKey;

    /// Whether any number of rows can be selected.
    const MULTIPLE: bool;

    /// The keys that are selected. A tracked read.
    fn keys(&self) -> Vec<Self::Key>;

    /// Makes `keys` the selection; with one row, the first.
    fn set_keys(&self, keys: Vec<Self::Key>);
}

macro_rules! selections {
    ($($holder:ident),*) => {$(
        impl<K: SelectionKey> Selection for $holder<Option<K>> {
            type Key = K;

            const MULTIPLE: bool = false;

            fn keys(&self) -> Vec<K> {
                self.get().into_iter().collect()
            }

            fn set_keys(&self, keys: Vec<K>) {
                self.set(keys.into_iter().next());
            }
        }

        impl<K: SelectionKey> Selection for $holder<BTreeSet<K>> {
            type Key = K;

            const MULTIPLE: bool = true;

            fn keys(&self) -> Vec<K> {
                self.get().into_iter().collect()
            }

            fn set_keys(&self, keys: Vec<K>) {
                self.set(keys.into_iter().collect());
            }
        }
    )*};
}

selections!(State, Binding);

/// How many layouts are tried to bring a row into sight that was not made.
const REVEAL_TRIES: u8 = 8;

/// What is done with the key of a row that is activated.
type Activate = Rc<dyn Fn(&ItemKey)>;

/// The same, as the app gives it: with the key as it keys the selection.
type ActivateKey<K> = Rc<dyn Fn(&K)>;

/// The selection as the rows have it: by the keys of the `ForEach`, and not by their type.
struct Model {
    multiple: bool,
    get: Rc<dyn Fn() -> Vec<ItemKey>>,
    set: Rc<dyn Fn(Vec<ItemKey>)>,
    activate: Option<Activate>,
}

impl Model {
    fn new<S: Selection>(selection: S, activate: Option<ActivateKey<S::Key>>) -> Self {
        let selection = Rc::new(selection);
        let reading = selection.clone();

        Self {
            multiple: S::MULTIPLE,
            get: Rc::new(move || {
                reading
                    .keys()
                    .into_iter()
                    .map(IntoItemKey::into_item_key)
                    .collect()
            }),
            set: Rc::new(move |keys| {
                selection.set_keys(keys.iter().filter_map(S::Key::from_item_key).collect());
            }),
            activate: activate.map(|activate| {
                Rc::new(move |key: &ItemKey| {
                    if let Some(key) = S::Key::from_item_key(key) {
                        activate(&key);
                    }
                }) as Activate
            }),
        }
    }
}

/// Whether the modifier that shortcuts are made with is held.
fn has_primary(modifiers: &Modifiers) -> bool {
    let primary = primary_modifier();

    (primary.control || primary.super_key)
        && (!primary.control || modifiers.control)
        && (!primary.super_key || modifiers.super_key)
}

/// The selection of the rows of one stack, shared by the stack and each of its rows.
pub(crate) struct RowSelection {
    model: Rc<RefCell<Model>>,
    version: State<u64>,
    environment: RefCell<EnvironmentValues>,
    /// Shared O(1) lookup set recomputed once per selection change instead of per mounted row.
    selected_set: Computed<Rc<std::collections::HashSet<ItemKey>>>,
    /// The keys of the list, in order, as of its last change: all of them, built or not.
    keys: RefCell<Vec<ItemKey>>,
    /// The row that keys act on.
    cursor: State<Option<ItemKey>>,
    /// Where a range of rows from the keyboard or the pointer starts.
    anchor: RefCell<Option<ItemKey>>,
    /// Whether the row of the cursor shows that it has the keys.
    focused: State<bool>,
    /// The stack itself has keyboard focus, and not something in a row.
    holds_focus: Cell<bool>,
    claimed: Cell<bool>,
    axis: Cell<Axis>,
    rows: RefCell<HashMap<ItemKey, ElementId>>,
    tree: RefCell<Option<WeakTreeRef>>,
    /// The element of the stack, which finishes revealing a row that was not made.
    list: Cell<Option<ElementId>>,
    /// The row to bring into sight once it is made, and how many more tries it has.
    pending: RefCell<Option<(ItemKey, u8)>>,
    focus: RefCell<Option<FocusManager>>,
}

impl RowSelection {
    fn new(model: Model, environment: &EnvironmentValues) -> Self {
        let model = Rc::new(RefCell::new(model));
        let version = State::new(0_u64);
        let read_model = model.clone();
        let selected_set = Computed::new(move || {
            version.get();

            let read_keys = read_model.borrow().get.clone();

            Rc::new(
                read_keys()
                    .into_iter()
                    .collect::<std::collections::HashSet<ItemKey>>(),
            )
        });

        Self {
            model,
            version,
            environment: RefCell::new(environment.clone()),
            selected_set,
            keys: RefCell::default(),
            cursor: State::new(None),
            anchor: RefCell::default(),
            focused: State::new(false),
            holds_focus: Cell::new(false),
            claimed: Cell::new(false),
            axis: Cell::new(Axis::Vertical),
            rows: RefCell::default(),
            tree: RefCell::default(),
            list: Cell::new(None),
            pending: RefCell::default(),
            focus: RefCell::new(untrack(|| environment.get::<FocusKey>())),
        }
    }

    fn update_model(&self, next: Model, environment: &EnvironmentValues) {
        *self.model.borrow_mut() = next;
        *self.environment.borrow_mut() = environment.clone();
        *self.focus.borrow_mut() = untrack(|| environment.get::<FocusKey>());
        self.version.set(self.version.peek() + 1);
    }

    fn multiple(&self) -> bool {
        self.model.borrow().multiple
    }

    /// Takes the selection for the list of `items`, if no list took it: the rows are then made
    /// from the items with the selection, and the list is of this axis. The items that give no row
    /// are the same where it was taken before.
    pub(crate) fn claim(self: &Rc<Self>, items: &Items, axis: Option<Axis>) -> Items {
        if self.claimed.replace(true) {
            return items.clone();
        }

        // Release the claim if the owning `ForEach` unmounts (e.g. inside an `If` branch).
        let release = self.clone();
        elg_reactive::on_scope_end(move || {
            release.claimed.set(false);
        });

        self.axis.set(axis.unwrap_or(Axis::Vertical));

        let (selection, items) = (self.clone(), items.clone());

        Rc::new(move |environment: &EnvironmentValues| {
            let list = items(environment);
            let new_keys: Vec<ItemKey> = list.iter().map(|item| item.key.clone()).collect();

            // Written without tracking: this runs where the items are followed, and what the
            // selection changes is not to make the list again.
            if let Some(cursor) = selection.cursor.peek()
                && !new_keys.contains(&cursor)
            {
                selection.cursor.set(None);
            }

            {
                let mut anchor = selection.anchor.borrow_mut();
                if anchor.as_ref().is_some_and(|key| !new_keys.contains(key)) {
                    *anchor = None;
                }
            }

            *selection.keys.borrow_mut() = new_keys;

            list.into_iter()
                .map(|item| selectable(&selection, item))
                .collect()
        })
    }

    fn usable(&self) -> bool {
        self.version.get();

        let environment = self.environment.borrow().clone();

        !environment.get::<DisabledKey>()
    }

    fn contains(&self, key: &ItemKey) -> bool {
        self.selected_set.get().contains(key)
    }

    fn select(&self, keys: Vec<ItemKey>) {
        let set = self.model.borrow().set.clone();

        set(keys);
    }

    /// The keys from `from` to `to`, in the order of the list; just `to` if either is not there.
    fn range(&self, from: &ItemKey, to: &ItemKey) -> Vec<ItemKey> {
        let keys = self.keys.borrow();
        let positions = (
            keys.iter().position(|key| key == from),
            keys.iter().position(|key| key == to),
        );

        match positions {
            (Some(from), Some(to)) => keys[from.min(to)..=from.max(to)].to_vec(),
            _ => vec![to.clone()],
        }
    }

    /// What a press on the row of `key` does.
    fn click(&self, key: &ItemKey, modifiers: &Modifiers) {
        let (get, multiple) = {
            let model = self.model.borrow();

            (model.get.clone(), model.multiple)
        };
        let current = get();

        if multiple && modifiers.shift {
            let from = self.anchor.borrow().clone().unwrap_or_else(|| key.clone());

            self.select(self.range(&from, key));
        } else if has_primary(modifiers) {
            if current.contains(key) {
                self.select(current.into_iter().filter(|other| other != key).collect());
            } else if multiple {
                self.select(current.into_iter().chain([key.clone()]).collect());
            } else {
                self.select(vec![key.clone()]);
            }

            *self.anchor.borrow_mut() = Some(key.clone());
        } else {
            self.select(vec![key.clone()]);

            *self.anchor.borrow_mut() = Some(key.clone());
        }

        self.cursor.set(Some(key.clone()));
    }

    /// Where the cursor is in the list, or on the first row that is selected.
    fn current_index(&self) -> Option<usize> {
        let keys = self.keys.borrow();
        let cursor = self.cursor.peek();

        if let Some(index) = cursor
            .as_ref()
            .and_then(|cursor| keys.iter().position(|key| key == cursor))
        {
            return Some(index);
        }

        let selected = untrack(|| self.selected_set.get());

        keys.iter().position(|key| selected.contains(key))
    }

    /// Moves the cursor to `key`, selecting it, or the range to it when `extend`.
    fn move_to(&self, key: &ItemKey, extend: bool) {
        if extend && self.multiple() {
            let from = self
                .anchor
                .borrow()
                .clone()
                .or_else(|| self.cursor.peek())
                .unwrap_or_else(|| key.clone());

            self.select(self.range(&from, key));
        } else {
            self.select(vec![key.clone()]);

            *self.anchor.borrow_mut() = Some(key.clone());
        }

        self.cursor.set(Some(key.clone()));
        self.focused.set(true);
        self.reveal(key);
    }

    fn tree(&self) -> Option<crate::tree::TreeRef> {
        self.tree.borrow().as_ref().and_then(WeakTreeRef::upgrade)
    }

    /// Scrolls the row into sight. A row that is not made, in a lazy list, is brought near by
    /// where it is thought to be, and the rest is done when it is made.
    fn reveal(&self, key: &ItemKey) {
        let row = self.rows.borrow().get(key).copied();

        // A row that is made but not placed yet has no place to scroll to.
        let placed = |tree: &crate::tree::TreeRef, row| tree.frame(row).is_some();

        match (row, self.tree()) {
            (Some(row), Some(tree)) if placed(&tree, row) => {
                self.pending.borrow_mut().take();
                tree.reveal(row);
            }
            (_, Some(tree)) => {
                *self.pending.borrow_mut() = Some((key.clone(), REVEAL_TRIES));

                self.reveal_near(&tree, key);
            }
            _ => {}
        }
    }

    /// Scrolls to where the item of the list is thought to be, and has the list made again.
    fn reveal_near(&self, tree: &crate::tree::TreeRef, key: &ItemKey) {
        let Some(list) = self.list.get() else {
            return;
        };
        let Some((lazy, axis, offset)) = tree.item_offset(list, key) else {
            return;
        };
        let Some(frame) = tree.frame(lazy) else {
            return;
        };
        let place = match axis {
            Axis::Vertical => Rect::new(frame.x, frame.y + offset, frame.width, 1.0),
            Axis::Horizontal => Rect::new(frame.x + offset, frame.y, 1.0, frame.height),
        };

        tree.reveal_rect(lazy, place);
        tree.request_sync(list);
    }

    /// After a layout: the row that was to be brought into sight, made now or not yet.
    fn finish_reveal(&self) {
        let Some((key, tries)) = self.pending.borrow().clone() else {
            return;
        };

        if self.rows.borrow().contains_key(&key) {
            self.reveal(&key);

            return;
        }

        *self.pending.borrow_mut() = tries.checked_sub(1).map(|left| (key.clone(), left));

        if tries > 0
            && let Some(tree) = self.tree()
        {
            self.reveal_near(&tree, &key);
        }
    }

    /// A key that moves along the list: the arrows of the axis, Home and End. Returns whether it
    /// was one.
    fn step(&self, key: Key, extend: bool) -> bool {
        let (back, forward) = match self.axis.get() {
            Axis::Vertical => (Key::Up, Key::Down),
            Axis::Horizontal => (Key::Left, Key::Right),
        };

        if !matches!(key, Key::Home | Key::End) && key != back && key != forward {
            return false;
        }

        let target_key = {
            let keys = self.keys.borrow();

            // With nothing in the list the key is still the list's.
            let Some(last) = keys.len().checked_sub(1) else {
                return true;
            };

            drop(keys);

            let index = self.current_index();
            let target = match key {
                Key::Home => 0,
                Key::End => last,
                key if key == forward => index.map_or(0, |index| (index + 1).min(last)),
                _ => index.map_or(last, |index| index.saturating_sub(1)),
            };

            self.keys.borrow().get(target).cloned()
        };

        if let Some(target_key) = target_key {
            self.move_to(&target_key, extend);
        }

        true
    }

    /// Every row is selected, where any number can be.
    fn select_all(&self) {
        if self.multiple() {
            self.select(self.keys.borrow().clone());
        }
    }

    fn activate(&self, key: &ItemKey) {
        let activate = self.model.borrow().activate.clone();

        if let Some(activate) = activate {
            activate(key);
        }
    }
}

/// An item as a row: its view is the row, made by the style, and takes the presses.
fn selectable(selection: &Rc<RowSelection>, item: ForEachItem) -> ForEachItem {
    let (key, build) = (item.key.clone(), item.view.clone());
    let selection = selection.clone();

    ForEachItem {
        view: Rc::new(move || {
            View::new(RowNode {
                selection: selection.clone(),
                key: key.clone(),
                content: build(),
            })
        }),
        ..item
    }
}

/// What a style of rows draws a row from: its content, and its state. The state reads are tracked,
/// so use them in reactive arguments; the body of a style is made once.
#[derive(Clone)]
pub struct RowConfiguration {
    content: View,
    axis: Axis,
    selected: Rc<Computed<bool>>,
    hovered: State<bool>,
    focused: Rc<Computed<bool>>,
    enabled: Rc<dyn Fn() -> bool>,
}

impl RowConfiguration {
    /// What the item of the list is.
    pub fn content(&self) -> View {
        self.content.clone()
    }

    /// The axis of the stack: rows usually span across it.
    pub fn axis(&self) -> Axis {
        self.axis
    }

    pub fn is_selected(&self) -> bool {
        self.selected.get()
    }

    pub fn is_hovered(&self) -> bool {
        self.hovered.get()
    }

    /// The row that keys act on, while the stack has keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.focused.get()
    }

    /// False inside `.disabled(true)`.
    pub fn is_enabled(&self) -> bool {
        (self.enabled)()
    }
}

/// How rows look. The stack handles the pointer, keys and focus itself; the style only draws.
pub trait RowStyle: 'static {
    /// The appearance of a row, made once for it, where the environment of the row is current.
    fn make_body(&self, row: RowConfiguration) -> View;
}

crate::environment::define_style_key! {
    any = AnyRowStyle,
    key = RowStyleKey,
    trait = RowStyle,
    name = "elg.row_style",
    default = HighlightRowStyle::default(),
    any_doc = "A style of rows as the environment holds it.",
    key_doc = "The style of the selectable rows below, which is read when a row is made.",
}

/// Whether the row that a view is in is selected.
pub struct RowSelectedKey;

impl EnvironmentKey for RowSelectedKey {
    type Value = bool;

    const NAME: &'static str = "elg.row_selected";

    fn default_value(_: &EnvironmentValues) -> bool {
        false
    }
}

/// The style of the rows inside a view.
#[crate::dot_helpers]
pub trait RowStyleExt: IntoView + Sized {
    fn row_style(self, style: impl RowStyle) -> View {
        self.environment::<RowStyleKey>(AnyRowStyle::new(style))
    }
}

impl<V: IntoView> RowStyleExt for V {}

/// Just the content, for rows that show their state themselves, by `RowSelectedKey`.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainRowStyle;

impl RowStyle for PlainRowStyle {
    fn make_body(&self, row: RowConfiguration) -> View {
        row.content()
    }
}

/// The content, padded, on a rounded highlight: the tint while selected, with the text in the
/// colour on it, faint while hovered, and outlined in the tint while it has the keys. The default.
#[derive(Clone)]
pub struct HighlightRowStyle {
    /// The highlight of a selected row; the tint where none.
    pub selected: Option<Prop<Color>>,
    /// The text and icons of a selected row.
    pub on_selected: Prop<Color>,
    /// The highlight of a hovered row, shown at half strength.
    pub hovered: Prop<Color>,
    pub corner_radius: f32,
    /// Around the content, inside the highlight.
    pub padding: EdgeInsets,
}

impl Default for HighlightRowStyle {
    fn default() -> Self {
        Self {
            selected: None,
            on_selected: ThemeColor::OnAccent.into_prop(),
            hovered: ThemeColor::Outline.into_prop(),
            corner_radius: 6.0,
            padding: EdgeInsets::symmetric(8.0, 4.0),
        }
    }
}

#[crate::dot_helpers]
impl HighlightRowStyle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn selected(mut self, color: impl IntoProp<Color>) -> Self {
        self.selected = Some(color.into_prop());

        self
    }

    pub fn on_selected(mut self, color: impl IntoProp<Color>) -> Self {
        self.on_selected = color.into_prop();

        self
    }

    pub fn hovered(mut self, color: impl IntoProp<Color>) -> Self {
        self.hovered = color.into_prop();

        self
    }

    pub fn corner_radius(mut self, radius: impl Number) -> Self {
        let radius = radius.to_f32();
        self.corner_radius = radius;

        self
    }

    pub fn padding(mut self, padding: EdgeInsets) -> Self {
        self.padding = padding;

        self
    }
}

impl RowStyle for HighlightRowStyle {
    fn make_body(&self, row: RowConfiguration) -> View {
        let (own_selected, on_selected, hovered) = (
            self.selected.clone(),
            self.on_selected.clone(),
            self.hovered.clone(),
        );
        let (axis, radius) = (row.axis(), self.corner_radius);
        let state = row.clone();
        let fill = Prop::from_environment(move |environment: &EnvironmentValues| {
            ShapeStyle::Color(if state.is_selected() {
                let base = own_selected
                    .as_ref()
                    .map_or_else(|| environment.get::<TintKey>(), |own| own.get(environment));

                if state.is_enabled() {
                    base
                } else {
                    base.with_opacity(0.5)
                }
            } else if state.is_hovered() && state.is_enabled() {
                hovered.get(environment).with_opacity(0.5)
            } else {
                Color::CLEAR
            })
        });
        let state = row.clone();
        let text = Prop::from_environment(move |environment: &EnvironmentValues| {
            if state.is_selected() {
                on_selected.get(environment)
            } else {
                environment.get::<ForegroundKey>()
            }
        });
        let state = row.clone();
        let ring = Prop::from_environment(move |environment: &EnvironmentValues| {
            if state.is_focused() && !state.is_selected() {
                environment.get::<TintKey>()
            } else {
                Color::CLEAR
            }
        });
        let across = match axis {
            Axis::Vertical => FlexibleFrameOptions::default()
                .max_width(f32::INFINITY)
                .alignment(Alignment::LEADING),
            Axis::Horizontal => FlexibleFrameOptions::default()
                .max_height(f32::INFINITY)
                .alignment(Alignment::TOP_LEADING),
        };

        row.content()
            .foreground_style(text)
            .padding_insets(self.padding)
            .frame_flexible(across)
            .background_in(fill, Shape::rounded_rectangle(radius))
            .border_in(ring, 2.0, Shape::rounded_rectangle(radius))
    }
}

/// Shared state for a mounted selectable row so [`RowNode::update`] can swap its tag, selection,
/// and content in place while preserving hover and selection state.
struct RowShared {
    selection: RefCell<Rc<RowSelection>>,
    key: RefCell<ItemKey>,
    environment: RefCell<EnvironmentValues>,
    version: State<u64>,
    content_slot: ViewSlot,
    row_element: Cell<Option<ElementId>>,
}

impl RowShared {
    fn enabled(&self) -> bool {
        self.version.get();

        let (selection, environment) = (
            self.selection.borrow().clone(),
            self.environment.borrow().clone(),
        );

        selection.usable() && !environment.get::<DisabledKey>()
    }
}

/// A row that is made from the item of a list that is selectable.
struct RowNode {
    selection: Rc<RowSelection>,
    key: ItemKey,
    content: View,
}

impl ViewNode for RowNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let hovered = State::new(false);
        let shared = Rc::new(RowShared {
            selection: RefCell::new(self.selection.clone()),
            key: RefCell::new(self.key.clone()),
            environment: RefCell::new(context.environment().clone()),
            version: State::new(0),
            content_slot: ViewSlot::new(self.content.clone()),
            row_element: Cell::new(None),
        });

        // Computed, so that a row looks at its own state only when it changes.
        let selected = Rc::new(Computed::new({
            let shared = shared.clone();

            move || {
                shared.version.get();

                let selection = shared.selection.borrow().clone();
                let key = shared.key.borrow().clone();

                selection.contains(&key)
            }
        }));
        let focused = Rc::new(Computed::new({
            let shared = shared.clone();

            move || {
                shared.version.get();

                let selection = shared.selection.borrow().clone();
                let key = shared.key.borrow().clone();

                selection.focused.get() && selection.cursor.get().as_ref() == Some(&key)
            }
        }));
        let enabled: Rc<dyn Fn() -> bool> = {
            let shared = shared.clone();

            Rc::new(move || shared.enabled())
        };
        let style = untrack(|| context.environment().get::<RowStyleKey>());

        // What is in a row is seen as in a control: its text does not select.
        let mut inside = context.environment().clone();
        let reading = selected.clone();

        inside.set::<InControlKey>(true);
        inside.set::<RowSelectedKey>(Prop::from_fn(move || reading.get()));

        let body = {
            let _scope = crate::environment::EnvironmentScope::enter(&inside);

            style.0.make_body(RowConfiguration {
                content: shared.content_slot.view(),
                axis: self.selection.axis.get(),
                selected: selected.clone(),
                hovered,
                focused,
                enabled: enabled.clone(),
            })
        };
        let handler_shared = shared.clone();
        let register_shared = shared.clone();
        let row = handled_then(
            body,
            move |_| {
                handler_ref(RowHandler {
                    shared: handler_shared.clone(),
                    hovered,
                    enabled: enabled.clone(),
                    pending_touch: None,
                })
            },
            move |_, id| {
                register_shared.row_element.set(Some(id));

                let selection = register_shared.selection.borrow().clone();
                let row_key = register_shared.key.borrow().clone();

                selection.rows.borrow_mut().insert(row_key.clone(), id);

                // A row that was to be brought into sight is in the tree: its place is known after
                // the next layout.
                if let (Some((pending, _)), Some(list), Some(tree)) = (
                    selection.pending.borrow().as_ref(),
                    selection.list.get(),
                    selection.tree(),
                ) && *pending == row_key
                {
                    tree.request_sync(list);
                }

                // A row that is made again for a key is in the map before the old one ends.
                let cleanup = register_shared.clone();

                on_scope_end(move || {
                    let selection = cleanup.selection.borrow().clone();
                    let key = cleanup.key.borrow().clone();
                    let mut rows = selection.rows.borrow_mut();

                    if rows.get(&key) == Some(&id) {
                        rows.remove(&key);
                    }
                });
            },
        );

        let access_selected = shared.clone();
        let access_click = shared.clone();
        let spec = AccessibilitySpec {
            role: Some(AccessRole::ListBoxOption),
            combine: true,
            selected: Some(Rc::new(move || {
                let selection = access_selected.selection.borrow().clone();
                let key = access_selected.key.borrow().clone();

                untrack(|| selection.contains(&key))
            })),
            action: Some(Rc::new(move || {
                let selection = access_click.selection.borrow().clone();
                let key = access_click.key.borrow().clone();

                selection.click(&key, &Modifiers::default());
            })),
            ..AccessibilitySpec::default()
        };

        let id = with_accessibility(row, spec)
            .lower(&context.with_environment(inside).with_spacer_axis(None));

        context.tree().keep_binding(id, "row_shared", shared);

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<RowNode>()) else {
            return false;
        };

        if self.selection.axis.get() != old.selection.axis.get() {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "row_shared")
            .and_then(|entry| entry.downcast::<RowShared>().ok())
        else {
            return false;
        };

        let prev_selection = shared.selection.borrow().clone();
        let prev_key = shared.key.borrow().clone();

        if !Rc::ptr_eq(&prev_selection, &self.selection) || prev_key != self.key {
            if let Some(row_id) = shared.row_element.get() {
                {
                    let mut rows = prev_selection.rows.borrow_mut();

                    if rows.get(&prev_key) == Some(&row_id) {
                        rows.remove(&prev_key);
                    }
                }

                self.selection
                    .rows
                    .borrow_mut()
                    .insert(self.key.clone(), row_id);
            }

            *shared.selection.borrow_mut() = self.selection.clone();
            *shared.key.borrow_mut() = self.key.clone();
        }

        *shared.environment.borrow_mut() = context.environment().clone();
        shared.content_slot.update(&self.content);
        shared.version.set(shared.version.peek() + 1);

        true
    }
}

/// What a row does with the pointer: a press selects it.
struct RowHandler {
    shared: Rc<RowShared>,
    hovered: State<bool>,
    enabled: Rc<dyn Fn() -> bool>,
    pending_touch: Option<(u32, Modifiers)>,
}

impl EventHandler for RowHandler {
    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        if event.kind == PointerKind::Cancel {
            self.pending_touch = None;

            return EventResult::NONE;
        }

        if event.button != PointerButton::Left {
            return EventResult::NONE;
        }

        if event.source == PointerSource::Touch {
            match event.kind {
                PointerKind::Down => {
                    if !(self.enabled)() {
                        return EventResult::NONE;
                    }

                    self.pending_touch = Some((event.click_count, event.modifiers));

                    return EventResult {
                        consumed: true,
                        redraw: false,
                        cancellable: true,
                    };
                }
                PointerKind::Up => {
                    let Some((clicks, modifiers)) = self.pending_touch.take() else {
                        return EventResult::NONE;
                    };

                    if !(self.enabled)() || !crate::events::contains(frame, event.location) {
                        return EventResult::consumed();
                    }

                    let selection = self.shared.selection.borrow().clone();
                    let key = self.shared.key.borrow().clone();

                    selection.click(&key, &modifiers);

                    if clicks == 2 && modifiers == Modifiers::default() {
                        selection.activate(&key);
                    }

                    return EventResult {
                        consumed: true,
                        redraw: true,
                        cancellable: true,
                    };
                }
                _ => return EventResult::NONE,
            }
        }

        if event.kind != PointerKind::Down {
            return EventResult::NONE;
        }

        if !(self.enabled)() {
            return EventResult::NONE;
        }

        let selection = self.shared.selection.borrow().clone();
        let key = self.shared.key.borrow().clone();

        selection.click(&key, &event.modifiers);

        if event.click_count == 2 && event.modifiers == Modifiers::default() {
            selection.activate(&key);
        }

        EventResult {
            consumed: true,
            redraw: true,
            cancellable: true,
        }
    }

    fn hover(&mut self, inside: bool) -> EventResult {
        self.hovered.set(inside);

        EventResult::NONE
    }

    /// The highlight follows the pointer at once.
    fn hover_delay(&self) -> Option<HoverDelay> {
        Some(HoverDelay::default())
    }

    /// A press anywhere on the row, between what it holds too, is the row's.
    fn covers_frame(&self) -> bool {
        true
    }
}

/// What the stack does with the keyboard: it is one stop of Tab, and its keys move among the rows.
struct ListHandler {
    selection: Rc<RowSelection>,
}

impl EventHandler for ListHandler {
    fn key(&mut self, event: &KeyEvent) -> EventResult {
        let selection = &self.selection;

        // The keys of what is in a row are its own.
        if event.kind != KeyKind::Down || !selection.usable() || !selection.holds_focus.get() {
            return EventResult::NONE;
        }

        let modifiers = &event.modifiers;
        let plain = !has_primary(modifiers) && !modifiers.alt;

        if plain && selection.step(event.key, modifiers.shift) {
            return EventResult {
                consumed: true,
                redraw: true,
                cancellable: false,
            };
        }

        let select_all = has_primary(modifiers)
            && !modifiers.shift
            && !modifiers.alt
            && event.key == Key::Letter('A');

        if select_all && selection.multiple() {
            selection.select_all();

            return EventResult {
                consumed: true,
                redraw: true,
                cancellable: false,
            };
        }

        if event.key == Key::Enter && *modifiers == Modifiers::default() {
            let target = selection
                .current_index()
                .and_then(|index| selection.keys.borrow().get(index).cloned());

            let Some(target) = target else {
                return EventResult::NONE;
            };

            if !event.repeat {
                selection.activate(&target);
            }

            return EventResult::consumed();
        }

        EventResult::NONE
    }

    fn focusable(&self) -> bool {
        self.selection.usable()
    }

    /// Like a focus ring: the row shows that it has the keys for the keyboard, and not for clicks.
    fn focus(&mut self, focused: bool) -> EventResult {
        let selection = &self.selection;
        let visible = selection
            .focus
            .borrow()
            .as_ref()
            .is_some_and(FocusManager::ring_visible);

        selection.holds_focus.set(focused);
        selection.focused.set(focused && visible);

        EventResult::NONE
    }
}

/// Focusable list-box element that owns both `ListHandler` and `AccessRole::ListBox` directly,
/// so screen-reader focus lookup, `AccessibilityActionKind::Focus`, and single-item lists all
/// resolve on the list element without pushing `ListBox` onto a single `ListBoxOption` child.
struct ListBoxElement {
    selection: Rc<RowSelection>,
    multiple: bool,
    binding: crate::events::target::EventBinding,
    child_view: View,
}

impl crate::tree::ElementKind for ListBoxElement {
    fn name(&self) -> &'static str {
        "ListBox"
    }

    fn event_binding(&self) -> Option<crate::events::target::EventBinding> {
        Some(self.binding.clone())
    }

    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        untrack(|| {
            info.role = AccessRole::ListBox;
            info.multiselectable = self.multiple;
            info.disabled = !self.selection.usable();
            info.can_focus = !info.disabled;
        });
    }

    fn measure(
        &mut self,
        layout: &mut crate::layout::Layout<'_>,
        id: ElementId,
        proposal: elg_geometry::ProposedSize,
    ) -> elg_geometry::Size {
        layout
            .children(id)
            .first()
            .map_or(elg_geometry::Size::default(), |content| {
                layout.size_that_fits(*content, proposal)
            })
    }

    fn arrange(
        &mut self,
        layout: &mut crate::layout::Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: elg_geometry::ProposedSize,
    ) {
        if let Some(content) = layout.children(id).first().copied() {
            layout.place(
                content,
                elg_geometry::Point::new(bounds.x, bounds.y),
                proposal,
            );
        }
    }

    fn wrapped_child(
        &self,
        layout: &crate::layout::Layout<'_>,
        id: ElementId,
    ) -> Option<ElementId> {
        layout.children(id).first().copied()
    }

    fn paint(
        &mut self,
        layout: &mut crate::layout::Layout<'_>,
        id: ElementId,
        list: &mut crate::graphics::paint::DisplayList,
    ) {
        if let Some(content) = layout.children(id).first().copied() {
            layout.paint(content, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut crate::layout::Layout<'_>,
        id: ElementId,
        point: elg_geometry::Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        layout
            .children(id)
            .first()
            .copied()
            .is_some_and(|content| layout.hit_test(content, point, path))
    }
}

/// A stack with rows that can be selected.
struct SelectionNode {
    content: View,
    make: Rc<dyn Fn(&EnvironmentValues) -> Model>,
}

impl ViewNode for SelectionNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let selection = Rc::new(RowSelection::new(
            (self.make)(context.environment()),
            context.environment(),
        ));
        let multiple = selection.multiple();

        *selection.tree.borrow_mut() = Some(context.tree().downgrade());

        let scoped = View::new(RowsScope {
            content: self.content.clone(),
            selection: selection.clone(),
        });
        let binding = crate::events::target::EventBinding {
            handler: handler_ref(ListHandler {
                selection: selection.clone(),
            }),
            enabled: true,
            filtered: true,
            environment: context.environment().clone(),
        };
        let id = context.tree().insert(ListBoxElement {
            selection: selection.clone(),
            multiple,
            binding,
            child_view: scoped.clone(),
        });

        watch_owned_children(context, id);
        context.bind_as(
            id,
            "enabled",
            Prop::from_environment(|environment| !environment.get::<DisabledKey>()),
            |element: &mut ListBoxElement, enabled| {
                element.binding.enabled = enabled;

                crate::tree::Change::None
            },
        );
        let child = scoped.lower_owned(context);

        context.tree().attach(id, child);

        let finishing = selection.clone();

        selection.list.set(Some(id));
        context
            .tree()
            .register_sync(id, Rc::new(move || finishing.finish_reveal()));

        if !selection.claimed.get() {
            log_warning("selection(): there is no stack over a ForEach inside to take the rows");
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
        if old
            .as_any()
            .and_then(|old| old.downcast_ref::<SelectionNode>())
            .is_none()
        {
            return false;
        }

        let environment = context.environment().clone();
        let next_model = (self.make)(&environment);
        let next_multiple = next_model.multiple;
        let mut parts: Option<(Rc<RowSelection>, View)> = None;

        context.tree().update_kind::<ListBoxElement>(id, |element| {
            element.multiple = next_multiple;
            element.binding.environment = environment.clone();
            parts = Some((element.selection.clone(), element.child_view.clone()));

            crate::tree::Change::None
        });

        let Some((selection, prev_child)) = parts else {
            return false;
        };

        selection.update_model(next_model, &environment);

        if !context.rebind::<ListBoxElement, bool>(
            id,
            "enabled",
            Prop::from_environment(|environment| !environment.get::<DisabledKey>()),
        ) {
            return false;
        }

        let next_scoped = View::new(RowsScope {
            content: self.content.clone(),
            selection,
        });

        context.tree().update_kind::<ListBoxElement>(id, |element| {
            element.child_view = next_scoped.clone();

            crate::tree::Change::None
        });

        update_only_child(&next_scoped, &prev_child, id, context)
    }
}

/// Makes what is inside as the selection waits for the stack that takes it.
struct RowsScope {
    content: View,
    selection: Rc<RowSelection>,
}

impl ViewNode for RowsScope {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        self.content
            .lower(&context.with_rows(Some(self.selection.clone())))
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> UpdateOutcome {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<RowsScope>()) else {
            return UpdateOutcome::Failed;
        };

        if !Rc::ptr_eq(&self.selection, &old.selection) {
            return UpdateOutcome::Failed;
        }

        self.content.update_outcome(
            &old.content,
            id,
            depth + 1,
            &context.with_rows(Some(self.selection.clone())),
        )
    }
}

/// Makes the rows of a stack over a `ForEach` selectable.
#[crate::dot_helpers]
pub trait SelectionExt: IntoView + Sized {
    /// Puts the selection in `selection`, by the keys of the `ForEach`: with an `Option<K>` one row
    /// can be selected, with a `BTreeSet<K>` any number, by Ctrl or Cmd with a click, by Shift with
    /// a click, and by Ctrl or Cmd with A. Put it on the stack that holds the `ForEach`, which is
    /// one stop of Tab; its other children are not rows. The rows are drawn by `row_style`.
    fn selection<S: Selection>(self, selection: S) -> View {
        make_selection(self.into_view(), selection, None)
    }

    /// The same, with the options that `options` makes: `on_activate` is called with the key of the
    /// row that Enter or a double click activates.
    fn selection_with<S: Selection>(
        self,
        selection: S,
        options: impl FnOnce(SelectionOptions<S::Key>) -> SelectionOptions<S::Key>,
    ) -> View {
        let options = options(SelectionOptions::default());

        make_selection(self.into_view(), selection, options.on_activate)
    }
}

/// What a selection does besides selecting.
pub struct SelectionOptions<K> {
    on_activate: Option<ActivateKey<K>>,
}

impl<K> Default for SelectionOptions<K> {
    fn default() -> Self {
        Self { on_activate: None }
    }
}

#[crate::dot_helpers]
impl<K: 'static> SelectionOptions<K> {
    /// Called with the key of the row that Enter or a double click activates.
    pub fn on_activate(mut self, on_activate: impl FnMut(&K) + 'static) -> Self {
        self.on_activate = Some(callback::action_with(on_activate));

        self
    }
}

impl<V: IntoView> SelectionExt for V {}

fn make_selection<S: Selection>(
    content: View,
    selection: S,
    activate: Option<ActivateKey<S::Key>>,
) -> View {
    View::new(SelectionNode {
        content,
        make: Rc::new(move |_| Model::new(selection.clone(), activate.clone())),
    })
}

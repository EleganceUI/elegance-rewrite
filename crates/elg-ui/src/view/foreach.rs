//! A list of views that follows a list of items: each item has a key, its view is made once and kept
//! while its key and its value stay, and it ends, with what it made, when the item goes.

use crate::environment::EnvironmentValues;
use crate::environment::prop::IntoProp;
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::tree::{ElementId, ElementKind, TreeRef};
use crate::view::transition::ExitingChildren;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::{Transition, current_animation};
use elg_core::log_warning;
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_reactive::{
    KeptStates, Scope, Signal, State, effect, on_scope_end, untrack, without_scope,
};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What names an item among the others: a number or a text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemKey {
    Number(i64),
    Text(String),
}

/// What can be the key of an item.
pub trait IntoItemKey {
    fn into_item_key(self) -> ItemKey;
}

macro_rules! number_keys {
    ($($number:ty),*) => {$(
        impl IntoItemKey for $number {
            fn into_item_key(self) -> ItemKey {
                ItemKey::Number(self as i64)
            }
        }
    )*};
}

number_keys!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl IntoItemKey for &str {
    fn into_item_key(self) -> ItemKey {
        ItemKey::Text(self.to_owned())
    }
}

impl IntoItemKey for String {
    fn into_item_key(self) -> ItemKey {
        ItemKey::Text(self)
    }
}

impl IntoItemKey for ItemKey {
    fn into_item_key(self) -> ItemKey {
        self
    }
}

/// One item of a list, as it is given to what mounts it.
#[derive(Clone)]
pub(crate) struct ForEachItem {
    pub key: ItemKey,
    /// What the item is, to tell a change of it: none for an item that is kept whatever it becomes.
    pub value: Option<Rc<dyn Any>>,
    pub equals: fn(&dyn Any, &dyn Any) -> bool,
    pub view: Rc<dyn Fn() -> View>,
}

fn same_value<T: PartialEq + 'static>(old: &dyn Any, new: &dyn Any) -> bool {
    match (old.downcast_ref::<T>(), new.downcast_ref::<T>()) {
        (Some(old), Some(new)) => old == new,
        _ => false,
    }
}

fn always(_: &dyn Any, _: &dyn Any) -> bool {
    true
}

/// What makes the items of a list, in the environment where the list is.
pub(crate) type Items = Rc<dyn Fn(&EnvironmentValues) -> Vec<ForEachItem>>;

/// Mounts a list's item producer, optionally reusing an existing `ItemStates<T>` container when
/// updating a `ForEach::signals` list in place.
type MakeItems = Rc<dyn Fn(Option<&Rc<dyn Any>>) -> (Items, Option<Rc<dyn Any>>)>;

/// A list of views, one for each item of a list that can change. The views of the items that are
/// kept are kept, and only those of new items are made. An item whose value changed is made again
/// only where the view it makes now is not the same as the one it made (`View::same_as`).
#[derive(Clone)]
pub struct ForEach {
    make_items: MakeItems,
    signal_type: Option<std::any::TypeId>,
}

impl ForEach {
    /// Creates a per-mount item producer, reusing `reused` (`ItemStates<T>`) when updating a
    /// `ForEach::signals` list of the same item type so live rows keep their `Signal<T>` handles.
    pub(crate) fn mount_items_with(
        &self,
        reused: Option<&Rc<dyn Any>>,
    ) -> (Items, Option<Rc<dyn Any>>) {
        (self.make_items)(reused)
    }

    /// The item `TypeId` when built with [`ForEach::signals`], or `None` for [`ForEach::new`].
    pub(crate) fn signal_type(&self) -> Option<std::any::TypeId> {
        self.signal_type
    }

    /// A view for each item, as `content` makes it. An item is kept while its key is in the list and
    /// its value is equal to what it was, or the view `content` makes of its new value is the same as
    /// the one it made (`View::same_as`); one whose view changed is made again.
    pub fn new<T, K, V>(
        items: impl IntoProp<Vec<T>>,
        key: impl Fn(&T) -> K + 'static,
        content: impl Fn(&T) -> V + 'static,
    ) -> Self
    where
        T: Clone + PartialEq + 'static,
        K: IntoItemKey,
        V: IntoView,
    {
        let items = items.into_prop();
        let (key, content) = (Rc::new(key), Rc::new(content));
        let producer: Items = Rc::new(move |environment: &EnvironmentValues| {
            items
                .get(environment)
                .into_iter()
                .map(|item| {
                    let key = key(&item).into_item_key();
                    let content = content.clone();
                    let shown = item.clone();

                    ForEachItem {
                        key,
                        value: Some(Rc::new(item)),
                        equals: same_value::<T>,
                        view: Rc::new(move || content(&shown).into_view()),
                    }
                })
                .collect()
        });

        Self {
            make_items: Rc::new(move |_| (producer.clone(), None)),
            signal_type: None,
        }
    }

    /// A view for each key, which follows its item: the view is made once and kept while the key is
    /// in the list, and `content` is given a signal of the item that changes with it.
    pub fn signals<T, K, V>(
        items: impl IntoProp<Vec<T>>,
        key: impl Fn(&T) -> K + 'static,
        content: impl Fn(Signal<T>) -> V + 'static,
    ) -> Self
    where
        T: Clone + PartialEq + 'static,
        K: IntoItemKey,
        V: IntoView,
    {
        let items = items.into_prop();
        let (key, content) = (Rc::new(key), Rc::new(content));

        Self {
            make_items: Rc::new(move |reused| {
                let items = items.clone();
                let key = key.clone();
                let content = content.clone();
                // Owned by this mount's effect closure; reused across in-place updates of the same `T`.
                let states: Rc<ItemStates<T>> = reused
                    .and_then(|kept| kept.clone().downcast::<ItemStates<T>>().ok())
                    .unwrap_or_default();
                let kept_states: Rc<dyn Any> = states.clone();

                let producer: Items = Rc::new(move |environment: &EnvironmentValues| {
                    let list = items.get(environment);
                    let mut seen: HashMap<ItemKey, usize> = HashMap::new();
                    let mut kept = HashSet::new();
                    let mut updates: Vec<(State<T>, T)> = Vec::new();
                    let mut made = Vec::with_capacity(list.len());

                    {
                        let mut states = states.0.borrow_mut();

                        for item in list {
                            let item_key = key(&item).into_item_key();
                            let count = seen.entry(item_key.clone()).or_insert(0);
                            let slot_key = (item_key.clone(), *count);
                            *count += 1;

                            // Each `(key, occurrence)` has a state that follows its item.
                            let state = match states.get(&slot_key) {
                                Some(&state) => {
                                    updates.push((state, item));

                                    state
                                }
                                None => {
                                    let state = without_scope(|| State::new(item));

                                    states.insert(slot_key.clone(), state);

                                    state
                                }
                            };

                            kept.insert(slot_key);

                            let content = content.clone();

                            made.push(ForEachItem {
                                key: item_key,
                                value: None,
                                equals: always,
                                view: Rc::new(move || content(Signal::from(state)).into_view()),
                            });
                        }

                        // A state that is not kept ends now: with no scope of its own to end it, it
                        // would stay for as long as the mount does.
                        states.retain(|slot_key, state| {
                            let keep = kept.contains(slot_key);

                            if !keep {
                                state.dispose();
                            }

                            keep
                        });
                    }

                    // Apply item updates after releasing `states.0` borrow so re-entrant reads are safe.
                    for (state, value) in updates {
                        state.set(value);
                    }

                    made
                });

                (producer, Some(kept_states))
            }),
            signal_type: Some(std::any::TypeId::of::<T>()),
        }
    }
}

impl IntoView for ForEach {
    fn into_view(self) -> View {
        View::new(Fragment { list: self })
    }
}

/// The states that follow the items of one mount of a `ForEach::signals`, by `(key, occurrence)`.
/// They are created without a scope so removed items can be disposed immediately, and all remaining
/// states are disposed when the mount's effect drops.
struct ItemStates<T: 'static>(RefCell<HashMap<(ItemKey, usize), State<T>>>);

impl<T: 'static> Default for ItemStates<T> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<T: 'static> Drop for ItemStates<T> {
    fn drop(&mut self) {
        for state in self.0.borrow().values() {
            state.dispose();
        }
    }
}

/// A child of a list that is shown: its key, what it was made of, and the scope that its views made
/// their effects in.
struct Child {
    key: ItemKey,
    value: Option<Rc<dyn Any>>,
    body: RowBody,
    /// The element that comes and goes, around the one its view made.
    element: ElementId,
    /// Which of the items with this key it is: 0, unless keys repeat.
    occurrence: usize,
}

/// What a row of a list is made of: the view of its item, the element the view made, and what they need. They end
/// in the order of the fields: the effects of the elements, then what the last run of the item's view made, then
/// the states it keeps.
pub(crate) struct RowBody {
    /// Owns the effects of the elements.
    scope: Scope,
    /// Owns what the last run of the item's view made, which the view reads.
    run: Scope,
    /// The states that the item's view makes, which last from run to run.
    kept: KeptStates,
    /// The view the row shows, which the view of a new value of its item is compared with.
    view: View,
    pub(crate) element: ElementId,
}

impl RowBody {
    /// The row of `item`.
    pub(crate) fn make(item: &ForEachItem, context: &LowerContext) -> Self {
        let kept = KeptStates::new();
        let built = run_view(&kept, item, context);

        Self::made_with(kept, built, context)
    }

    /// The row of the view that [`follow`](Self::follow) built and could not update this one to, made again in
    /// place of this one, with the states this one keeps. This one is left to be ended.
    pub(crate) fn again(&self, built: Built, context: &LowerContext) -> Self {
        Self::made_with(self.kept.clone(), built, context)
    }

    fn made_with(kept: KeptStates, (run, view): Built, context: &LowerContext) -> Self {
        let scope = Scope::new();
        let element = scope.run(|| untrack(|| view.lower(context)));

        Self {
            scope,
            run,
            kept,
            view,
            element,
        }
    }

    /// Brings the row from `value`, what its item was, to `item`: none where it shows it now, as the value or the
    /// view it makes of it are the same, or the view updates its elements in place (`View::update`); else the view,
    /// which the row is to be made again from ([`again`](Self::again)).
    /// Follows a new item value: skips work when `force` is false and the value is unchanged,
    /// updates in place when possible, or returns the new built view when it must be remade.
    pub(crate) fn follow_with(
        &mut self,
        value: &Option<Rc<dyn Any>>,
        item: &ForEachItem,
        context: &LowerContext,
        force: bool,
    ) -> Option<Built> {
        use crate::view::update::UpdateOutcome;

        if !force && value_is_kept(value, item) {
            return None;
        }

        let (run, view) = run_view(&self.kept, item, context);

        // A view that is the same keeps the row: what was made for the comparison ends.
        if view.same_as(&self.view) {
            return None;
        }

        let outcome = self
            .scope
            .run(|| untrack(|| view.update_outcome(&self.view, self.element, 0, context)));

        match outcome {
            UpdateOutcome::Updated => {}
            UpdateOutcome::Replaced(made) => {
                let Some(parent) = context.tree().parent(self.element) else {
                    return Some((run, view));
                };

                context.tree().replace_child(parent, self.element, made);
                self.element = made;
            }
            UpdateOutcome::Failed => return Some((run, view)),
        }

        // What the last run made ends once nothing that is shown reads it.
        let last = std::mem::replace(&mut self.run, run);

        self.view = view;
        drop(last);

        None
    }
}

/// A view of an item, and the scope of what the run that made it made.
pub(crate) type Built = (Scope, View);

/// The view of `item`, made in a scope of its own, with its states kept in `kept`.
fn run_view(kept: &KeptStates, item: &ForEachItem, context: &LowerContext) -> Built {
    let scope = Scope::new();
    let _environment = crate::environment::EnvironmentScope::enter(context.environment());
    let mut built = None;

    scope.run(|| {
        untrack(|| {
            elg_core::run_app_code(elg_core::AppCode::Body, || {
                built = Some(kept.run(|| (item.view)()));
            })
        })
    });

    (scope, built.unwrap_or_else(View::empty))
}

/// What a list remembers between changes of its items.
#[derive(Default)]
struct ListState {
    /// Whether it has had items before; the first ones are never animated.
    started: Cell<bool>,
    /// Whether duplicate keys were reported.
    reported: Cell<bool>,
}

struct FragmentShared {
    raw_items: RefCell<Items>,
    states: RefCell<Option<Rc<dyn Any>>>,
    signal_type: Option<std::any::TypeId>,
    rows: Option<Rc<crate::controls::row_selection::RowSelection>>,
    context: RefCell<LowerContext>,
    force_update: Cell<bool>,
    swapped: State<u64>,
}

struct Fragment {
    list: ForEach,
}

impl ViewNode for Fragment {
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn is_for_each(&self) -> bool {
        true
    }

    fn as_for_each(&self) -> Option<ForEach> {
        Some(self.list.clone())
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let (mounted, states) = self.list.mount_items_with(None);
        let claimed_rows = context.rows().cloned();
        let row_context = match &claimed_rows {
            Some(_) => context.with_rows(None),
            None => context.clone(),
        };

        let exiting = ExitingChildren::default();
        let holder = context.tree().insert(FragmentElement {
            exiting: exiting.clone(),
        });
        let children: Rc<RefCell<Vec<Child>>> = Rc::default();

        exiting.register_sync(context.tree(), holder);

        let shared = Rc::new(FragmentShared {
            raw_items: RefCell::new(mounted),
            states: RefCell::new(states),
            signal_type: self.list.signal_type(),
            rows: claimed_rows.clone(),
            context: RefCell::new(row_context),
            force_update: Cell::new(false),
            swapped: State::new(0),
        });

        context
            .tree()
            .keep_binding(holder, "fragment", shared.clone());

        // Indirection lets `update()` swap `raw_items` without double-claiming `RowSelection`.
        let dynamic_items: Items = {
            let shared = shared.clone();

            Rc::new(move |environment: &EnvironmentValues| {
                let producer = shared.raw_items.borrow().clone();

                producer(environment)
            })
        };
        let items = match &claimed_rows {
            Some(rows) => rows.claim(&dynamic_items, context.spacer_axis()),
            None => dynamic_items,
        };

        let list_state = ListState::default();
        let tree = context.tree().clone();
        let ending = children.clone();
        let exiting = exiting.clone();

        // Reading the items subscribes this effect; making the views of the items does not.
        effect({
            let children = children.clone();

            move || {
                shared.swapped.get();

                let ctx = shared.context.borrow().clone();
                let list = items(ctx.environment());
                let force = shared.force_update.replace(false);

                untrack(|| {
                    set_items(
                        &tree,
                        &ctx,
                        holder,
                        &children,
                        &exiting,
                        &list_state,
                        list,
                        force,
                    )
                });
            }
        });

        // What the items made ends with the scope above, effects first.
        on_scope_end(move || {
            let ended: Vec<Child> = ending.borrow_mut().drain(..).collect();

            for child in ended {
                drop(child.body);
            }
        });

        holder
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
            .and_then(|old| old.downcast_ref::<Fragment>())
            .is_none()
        {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "fragment")
            .and_then(|shared| shared.downcast::<FragmentShared>().ok())
        else {
            return false;
        };

        // Must match signal item type and row-selection identity to preserve live handles.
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

        let reused = shared.states.borrow().clone();
        let (next_items, next_states) = self.list.mount_items_with(reused.as_ref());
        let row_context = match &shared.rows {
            Some(_) => context.with_rows(None),
            None => context.clone(),
        };

        *shared.raw_items.borrow_mut() = next_items;
        *shared.states.borrow_mut() = next_states;
        *shared.context.borrow_mut() = row_context;
        shared.force_update.set(true);
        shared.swapped.set(shared.swapped.peek() + 1);

        true
    }
}

/// Shows exactly `items`, in order. A child whose key and value are the same is kept, and one whose
/// value changed is kept where its view is the same (`follow`); one that is not is made, and the
/// children that are no longer there end.
#[allow(clippy::too_many_arguments)]
fn set_items(
    tree: &TreeRef,
    context: &LowerContext,
    holder: ElementId,
    shown: &Rc<RefCell<Vec<Child>>>,
    exiting: &ExitingChildren,
    state: &ListState,
    items: Vec<ForEachItem>,
    force_update: bool,
) {
    // The change is animated if what made it was, and the first items are not.
    let animation = current_animation().filter(|_| state.started.get());

    state.started.set(true);
    let mut old: Vec<Option<Child>> = shown.borrow_mut().drain(..).map(Some).collect();
    let mut by_key: std::collections::HashMap<ItemKey, usize> =
        std::collections::HashMap::with_capacity(old.len());

    for (index, slot) in old.iter().enumerate() {
        if let Some(child) = slot
            && child.occurrence == 0
        {
            by_key.entry(child.key.clone()).or_insert(index);
        }
    }

    let mut seen: HashSet<ItemKey> = HashSet::with_capacity(items.len());
    let mut next: Vec<Child> = Vec::with_capacity(items.len());
    let mut newly_mounted: Vec<ElementId> = Vec::new();

    for item in &items {
        let first = seen.insert(item.key.clone());

        if !first && !state.reported.replace(true) {
            log_warning(
                "ForEach has duplicate keys; items with a repeated key are rebuilt on every change",
            );
        }

        // The first item with a key can keep the child that had it.
        let had = first.then(|| by_key.remove(&item.key)).flatten();
        let made = match had.and_then(|index| old[index].as_mut().map(|child| (index, child))) {
            Some((index, child)) => {
                let old_body_el = child.body.element;

                match child
                    .body
                    .follow_with(&child.value, item, context, force_update)
                {
                    Some(built) => Some(child.body.again(built, context)),
                    None => {
                        // Kept, with the value it shows now.
                        if let Some(mut child) = old[index].take() {
                            if child.element == old_body_el {
                                child.element = child.body.element;
                            }
                            child.value = item.value.clone();
                            next.push(child);
                        }

                        None
                    }
                }
            }
            None => Some(RowBody::make(item, context)),
        };

        if let Some(body) = made {
            let child = mount(context, item, body, if first { 0 } else { 1 });

            newly_mounted.push(child.element);
            next.push(child);
        }
    }

    // What is not kept ends: its effects first, then its elements, which stay while they leave.
    for child in old.into_iter().flatten() {
        drop(child.body);

        exiting.remove_or_exit(tree, child.element, animation.as_deref(), ());
    }

    let order: Vec<ElementId> = next.iter().map(|child| child.element).collect();

    for child in &next {
        // New children are put under the holder; kept ones already are.
        tree.attach(holder, child.element);
    }

    for element in newly_mounted {
        tree.transition_in(element, animation.as_deref());
    }

    tree.set_child_order(holder, &order);
    tree.invalidate_layout(holder);

    *shown.borrow_mut() = next;
}

/// Whether `value`, what an item was, is what `item` is now.
fn value_is_kept(value: &Option<Rc<dyn Any>>, item: &ForEachItem) -> bool {
    match (value, &item.value) {
        (None, None) => true,
        (Some(old), Some(new)) => (item.equals)(old.as_ref(), new.as_ref()),
        _ => false,
    }
}

/// The child of `item`, made of `body`, in an element that comes and goes around it.
fn mount(context: &LowerContext, item: &ForEachItem, body: RowBody, occurrence: usize) -> Child {
    let element = context
        .tree()
        .with_transition(body.element, Transition::opacity());

    Child {
        key: item.key.clone(),
        value: item.value.clone(),
        body,
        element,
        occurrence,
    }
}

/// The element of a list: its children are those that a layout around it lays out, and on its own it
/// stacks them in a column.
struct FragmentElement {
    exiting: ExitingChildren,
}

impl FragmentElement {
    /// The children that are shown now: those that are not on their way out.
    fn shown(&self, layout: &Layout<'_>, id: ElementId) -> Vec<ElementId> {
        layout
            .layout_children(id)
            .into_iter()
            .filter(|child| !self.exiting.contains(*child))
            .collect()
    }
}

impl ElementKind for FragmentElement {
    fn name(&self) -> &'static str {
        "ForEach"
    }

    fn flattened_by_layouts(&self) -> bool {
        true
    }

    fn exiting_children(&self) -> Vec<ElementId> {
        self.exiting.ids()
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let mut size = Size::default();

        for child in self.shown(layout, id) {
            let fitted = layout.size_that_fits(child, proposal);

            size = Size::new(size.width.max(fitted.width), size.height + fitted.height);
        }

        size
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        let mut y = bounds.y;

        for child in self.shown(layout, id) {
            let size = layout.size_that_fits(child, proposal);

            layout.place(child, Point::new(bounds.x, y), proposal);

            y += size.height;
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let leaving = self.exiting.ids();

        // What is leaving is drawn where it was, behind what is there.
        for old in &leaving {
            layout.paint(*old, list);
        }

        for child in layout.paint_order(id) {
            if !leaving.contains(&child) {
                layout.paint(child, list);
            }
        }

        // What is over is removed by the layout that follows.
        if leaving.iter().any(|old| layout.exit_finished(*old)) {
            layout.request_sync(id);

            list.animating = true;
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        let leaving = self.exiting.ids();

        layout
            .paint_order(id)
            .into_iter()
            .rev()
            .filter(|child| !leaving.contains(child))
            .any(|child| layout.hit_test(child, point, path))
    }
}

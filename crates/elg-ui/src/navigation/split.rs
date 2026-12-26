//! Split views: panes side by side, or one above the other, with a divider between each two that
//! can be dragged, and the navigation split view made of them.

use crate::controls::control::IntoBinding;
use crate::environment::EnvironmentValues;
use crate::environment::prop::{IntoProp, Number, Prop};
use crate::events::event_element::handler_ref;
use crate::events::gestures::{AxisDragTracker, AxisDragUpdate, DragAxis};
use crate::events::target::EventBinding;
use crate::events::{
    EventHandler, EventResult, HoverDelay, PointerEvent, PointerKind, PointerStyle, contains,
};
use crate::graphics::decoration::DecorationExt;
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::layout::modifiers::{FlexibleFrameOptions, LayoutChild, LayoutModifier, ViewExt};
use crate::styles::theme::{ThemeColor, TintKey};
use crate::tree::{Change, ElementId, ElementKind, TreeRef, WeakTreeRef};
use crate::view::transition::TransitionExt;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::Transition;
use elg_core::{AppCode, run_app_code, throw_usage};
use elg_geometry::{Alignment, Axis, CornerRadii, Edges, Point, ProposedSize, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_platform::{PointerButton, PointerSource};
use elg_reactive::{Binding, Tracker, tracker};
use elg_render::display::{Clip, Command, RectCommand};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// How far beside a line a divider can still be grabbed.
const GRAB: f32 = 4.0;

/// How the dividers of a split view look.
#[derive(Clone)]
pub struct SplitViewOptions {
    /// The colour of the line.
    pub divider: Prop<Color>,
    /// The colour while the pointer is on it or it is dragged: the tint unless set.
    pub active_divider: Option<Prop<Color>>,
    /// The width of the line; below nothing is none.
    pub thickness: f32,
    /// The width of the line drawn over it while the pointer is on it or it is dragged.
    pub active_thickness: f32,
}

impl Default for SplitViewOptions {
    fn default() -> Self {
        Self {
            divider: ThemeColor::Outline.into_prop(),
            active_divider: None,
            thickness: 1.0,
            active_thickness: 3.0,
        }
    }
}

#[crate::dot_helpers]
impl SplitViewOptions {
    /// The colour of the line.
    pub fn divider(mut self, color: impl IntoProp<Color>) -> Self {
        self.divider = color.into_prop();

        self
    }

    /// The colour while the pointer is on it or it is dragged.
    pub fn active_divider(mut self, color: impl IntoProp<Color>) -> Self {
        self.active_divider = Some(color.into_prop());

        self
    }

    /// The width of the line, in points.
    pub fn thickness(mut self, thickness: impl Number) -> Self {
        self.thickness = thickness.to_f32();

        self
    }

    /// The width of the line drawn over it while the pointer is on it or it is dragged.
    pub fn active_thickness(mut self, thickness: impl Number) -> Self {
        self.active_thickness = thickness.to_f32();

        self
    }
}

/// What the dividers look like now.
#[derive(Clone, Copy)]
struct DividerLook {
    thickness: f32,
    active_thickness: f32,
    color: Color,
    active: Color,
}

/// What a pane can be: the least, the most, and what it starts at.
#[derive(Clone, Copy)]
struct Limits {
    min: f32,
    max: f32,
    ideal: f32,
}

/// What the split view and its dividers share.
struct SplitState {
    axis: Axis,
    look: DividerLook,
    /// The panes, as layouts around them see them, and the dividers between them.
    panes: Vec<ElementId>,
    dividers: Vec<ElementId>,
    /// The size each pane keeps unless the room says otherwise: where it started or was dragged.
    preferred: HashMap<ElementId, f32>,
    /// The sizes of the panes that were given one with [`PaneExt::pane_size`].
    given: HashMap<ElementId, Binding<Option<f32>>>,
    /// Tells when what was read of the sizes that were given changes.
    reads: Tracker,
    sizes: Vec<f32>,
    /// The sizes when the divider that is dragged was pressed.
    drag_sizes: Vec<f32>,
    across: f32,
    /// What the split view is, for the layout that a drag changes.
    id: Option<ElementId>,
    tree: Option<WeakTreeRef>,
    environment: EnvironmentValues,
}

type Shared = Rc<RefCell<SplitState>>;

fn along(axis: Axis, size: Size) -> f32 {
    match axis {
        Axis::Horizontal => size.width,
        Axis::Vertical => size.height,
    }
}

fn proposal(axis: Axis, along: Option<f32>, across: Option<f32>) -> ProposedSize {
    match axis {
        Axis::Horizontal => ProposedSize {
            width: along,
            height: across,
        },
        Axis::Vertical => ProposedSize {
            width: across,
            height: along,
        },
    }
}

fn limits(layout: &mut Layout<'_>, axis: Axis, pane: ElementId, across: Option<f32>) -> Limits {
    let fit = |layout: &mut Layout<'_>, offered: Option<f32>| {
        along(
            axis,
            layout.size_that_fits(pane, proposal(axis, offered, across)),
        )
    };
    let min = fit(layout, Some(0.0)).max(0.0);
    let max = fit(layout, Some(f32::INFINITY)).max(min);
    let ideal = fit(layout, None).clamp(min, max);

    Limits { min, max, ideal }
}

impl SplitState {
    /// The total width of the lines between the panes.
    fn lines(&self) -> f32 {
        if self.panes.is_empty() {
            0.0
        } else {
            self.look.thickness * (self.panes.len() - 1) as f32
        }
    }

    /// The sizes of the panes for `available` room: each at what it prefers, held to what it can
    /// be, and then the difference given to the panes with the highest layout priority first, the
    /// last of equals first.
    fn resolve(
        &mut self,
        layout: &mut Layout<'_>,
        available: f32,
        across: Option<f32>,
    ) -> Vec<f32> {
        let axis = self.axis;
        let mut ranges = Vec::new();
        let mut sizes = Vec::new();
        let mut total = 0.0;

        for pane in &self.panes {
            let range = limits(layout, axis, *pane, across);
            let size = self
                .preferred
                .get(pane)
                .copied()
                .unwrap_or(range.ideal)
                .clamp(range.min, range.max);

            ranges.push(range);
            sizes.push(size);

            total += size;
        }

        let priorities: Vec<f32> = self
            .panes
            .iter()
            .map(|pane| layout.layout_priority(*pane))
            .collect();
        let mut order: Vec<usize> = (0..sizes.len()).rev().collect();

        order.sort_by(|a, b| priorities[*b].total_cmp(&priorities[*a]));

        let mut difference = available - total;

        for index in order {
            if difference.abs() < 0.01 {
                break;
            }

            let next = (sizes[index] + difference).clamp(ranges[index].min, ranges[index].max);

            difference -= next - sizes[index];
            sizes[index] = next;
        }

        sizes
    }

    /// The divider `index`, between that pane and the next, was dragged by `offset` from where the
    /// press began. Only the two panes next to it change. Returns the sizes to write for those that were
    /// given one.
    fn drag(
        &mut self,
        layout: &mut Layout<'_>,
        divider: usize,
        offset: f32,
    ) -> Vec<(Binding<Option<f32>>, f32)> {
        if divider + 1 >= self.panes.len() || self.drag_sizes.len() != self.panes.len() {
            return Vec::new();
        }

        let across = Some(self.across);
        let first = limits(layout, self.axis, self.panes[divider], across);
        let second = limits(layout, self.axis, self.panes[divider + 1], across);
        let (a, b) = (self.drag_sizes[divider], self.drag_sizes[divider + 1]);
        let lowest = (first.min - a).max(b - second.max);
        let highest = (first.max - a).min(b - second.min);
        let delta = if lowest <= highest {
            offset.clamp(lowest, highest)
        } else {
            0.0
        };

        let mut written = Vec::new();

        for (pane, size) in [
            (self.panes[divider], a + delta),
            (self.panes[divider + 1], b - delta),
        ] {
            self.preferred.insert(pane, size);

            if let Some(given) = self.given.get(&pane) {
                written.push((*given, size));
            }
        }

        written
    }

    /// Takes the sizes that panes were given, and is told when they change. A pane whose size is none, or no
    /// size, is at its ideal one.
    fn read_given(&mut self, layout: &mut Layout<'_>, across: f32) {
        self.given = self
            .panes
            .iter()
            .filter_map(|pane| Some((*pane, layout.pane_size(*pane)?)))
            .collect();

        let sizes: Vec<(ElementId, Option<f32>)> = self.reads.track(|| {
            self.given
                .iter()
                .map(|(pane, given)| {
                    let mut size = None;

                    // The binding is the app's: one that panics is reported and counts as none.
                    run_app_code(AppCode::Layout, || size = given.get());

                    (*pane, size.filter(|size| size.is_finite()))
                })
                .collect()
        });

        for (pane, size) in sizes {
            let size = size.unwrap_or_else(|| limits(layout, self.axis, pane, Some(across)).ideal);

            self.preferred.insert(pane, size);
        }
    }
}

/// What is shared by a divider's handler and its element, which tell whether it is in use.
#[derive(Default)]
struct DividerFlags {
    hovered: Cell<bool>,
    dragging: Cell<bool>,
}

/// The handler of a divider: a press on it starts a drag, and moving drags it.
struct DividerHandler {
    shared: Shared,
    index: usize,
    flags: Rc<DividerFlags>,
    start: f32,
    touch: AxisDragTracker<Point>,
}

impl DividerHandler {
    fn along(&self, point: Point) -> f32 {
        match self.shared.borrow().axis {
            Axis::Horizontal => point.x,
            Axis::Vertical => point.y,
        }
    }
}

impl EventHandler for DividerHandler {
    fn pointer(&mut self, event: &PointerEvent, _frame: Rect) -> EventResult {
        if event.button != PointerButton::Left && event.kind != PointerKind::Cancel {
            return EventResult::NONE;
        }

        let redraw = EventResult {
            consumed: true,
            redraw: true,
            cancellable: false,
        };

        match event.kind {
            PointerKind::Down => {
                // On touch, defer locking the divider drag until finger motion moves along the
                // split axis, so perpendicular touch scrolling over a divider can still scroll.
                if event.source == PointerSource::Touch {
                    self.touch.begin(event.window_location, event.location);

                    return EventResult {
                        consumed: true,
                        redraw: false,
                        cancellable: true,
                    };
                }

                self.flags.dragging.set(true);
                self.start = self.along(event.location);

                let mut state = self.shared.borrow_mut();

                state.drag_sizes = state.sizes.clone();

                redraw
            }
            PointerKind::Move => {
                let drag_axis = match self.shared.borrow().axis {
                    Axis::Horizontal => DragAxis::Horizontal,
                    Axis::Vertical => DragAxis::Vertical,
                };

                match self.touch.check_move(event.window_location, drag_axis) {
                    AxisDragUpdate::Pending => {
                        return EventResult {
                            consumed: true,
                            redraw: false,
                            cancellable: true,
                        };
                    }
                    AxisDragUpdate::Locked(_, start_local) => {
                        self.flags.dragging.set(true);
                        self.start = self.along(start_local);

                        let mut state = self.shared.borrow_mut();

                        state.drag_sizes = state.sizes.clone();
                    }
                    AxisDragUpdate::Idle => {}
                }

                if !self.flags.dragging.get() {
                    return EventResult::NONE;
                }

                let offset = self.along(event.location) - self.start;
                let (tree, id) = {
                    let state = self.shared.borrow();

                    (state.tree.clone(), state.id)
                };

                // The drag is a change of what the panes prefer, which the layout picks up.
                if let (Some(tree), Some(id)) = (tree.and_then(|tree| tree.upgrade()), id) {
                    let shared = self.shared.clone();
                    let index = self.index;

                    let written =
                        tree.layout(|layout| shared.borrow_mut().drag(layout, index, offset));

                    tree.invalidate_layout(id);

                    // The app hears of it with nothing borrowed, as what it does may come back here.
                    for (given, size) in written {
                        given.set(Some(size));
                    }
                }

                redraw
            }
            PointerKind::Up | PointerKind::Cancel => {
                let was_dragging = self.flags.dragging.replace(false);
                let was_pending = self.touch.take_pending().is_some();

                if was_dragging || was_pending {
                    redraw
                } else {
                    EventResult::NONE
                }
            }
            _ => EventResult::NONE,
        }
    }

    fn hover(&mut self, inside: bool) -> EventResult {
        self.flags.hovered.set(inside);

        EventResult {
            redraw: true,
            ..EventResult::NONE
        }
    }

    fn pointer_style(&self, _location: Point) -> PointerStyle {
        match self.shared.borrow().axis {
            Axis::Horizontal => PointerStyle::ResizeHorizontal,
            Axis::Vertical => PointerStyle::ResizeVertical,
        }
    }

    /// The pointer changes at once.
    fn hover_delay(&self) -> Option<HoverDelay> {
        Some(HoverDelay::default())
    }
}

/// A divider: the area around the line that can be grabbed, and the line.
struct DividerElement {
    shared: Shared,
    flags: Rc<DividerFlags>,
    binding: EventBinding,
}

impl ElementKind for DividerElement {
    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        info.hidden = true;
    }

    fn name(&self) -> &'static str {
        "SplitDivider"
    }

    fn event_binding(&self) -> Option<EventBinding> {
        Some(self.binding.clone())
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        proposal.replacing_unspecified(Size::default())
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let bounds = layout.frame_of(id);
        let state = self.shared.borrow();
        let look = state.look;
        let active = self.flags.hovered.get() || self.flags.dragging.get();
        let width = if active {
            look.active_thickness
        } else {
            look.thickness
        };

        if width <= 0.0 || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }

        let color = if active {
            look.active
                .with_opacity(if self.flags.dragging.get() { 0.9 } else { 0.6 })
        } else {
            look.color
        };
        // Position the visible line at the center of the divider's drawn frame so it stays in sync
        // with animated layouts instead of reading target rects saved in `arrange`.
        let line = match state.axis {
            Axis::Horizontal => {
                let middle = bounds.x + bounds.width / 2.0;

                Rect::new(middle - width / 2.0, bounds.y, width, bounds.height)
            }
            Axis::Vertical => {
                let middle = bounds.y + bounds.height / 2.0;

                Rect::new(bounds.x, middle - width / 2.0, bounds.width, width)
            }
        };

        list.commands.push(Command::Rect(RectCommand {
            rect: line,
            radii: CornerRadii::default(),
            fill: ShapeStyle::Color(color),
            border: Color::CLEAR,
            border_width: 0.0,
        }));
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        _: &mut Vec<ElementId>,
    ) -> bool {
        contains(layout.frame_of(id), point)
    }
}

/// Panes with dividers between.
struct SplitElement {
    shared: Shared,
}

impl ElementKind for SplitElement {
    fn name(&self) -> &'static str {
        "Split"
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, offered: ProposedSize) -> Size {
        let (axis, dividers) = {
            let state = self.shared.borrow();

            (state.axis, state.dividers.clone())
        };
        let panes: Vec<ElementId> = layout
            .layout_children(id)
            .into_iter()
            .filter(|child| !dividers.contains(child))
            .collect();
        let (offered_along, offered_across) = match axis {
            Axis::Horizontal => (offered.width, offered.height),
            Axis::Vertical => (offered.height, offered.width),
        };
        let lines = if panes.is_empty() {
            0.0
        } else {
            self.shared.borrow().look.thickness * (panes.len() - 1) as f32
        };
        let pane_limits: Vec<Limits> = panes
            .iter()
            .map(|pane| limits(layout, axis, *pane, offered_across))
            .collect();
        let min_total = pane_limits.iter().map(|l| l.min).sum::<f32>() + lines;
        let max_total = pane_limits.iter().map(|l| l.max).sum::<f32>() + lines;
        let ideal_total = pane_limits.iter().map(|l| l.ideal).sum::<f32>() + lines;
        let along_size = match offered_along {
            Some(0.0) => min_total,
            Some(length) if length.is_infinite() => max_total,
            Some(length) if length.is_finite() => length.max(min_total),
            _ => ideal_total,
        };
        let cross_measure = |layout: &mut Layout<'_>, offer: Option<f32>| {
            panes
                .iter()
                .map(|pane| {
                    let size = layout.size_that_fits(*pane, proposal(axis, None, offer));

                    match axis {
                        Axis::Horizontal => size.height,
                        Axis::Vertical => size.width,
                    }
                })
                .fold(0.0_f32, f32::max)
        };
        let across_size = match offered_across {
            Some(0.0) => cross_measure(layout, Some(0.0)),
            Some(length) if length.is_infinite() => cross_measure(layout, Some(f32::INFINITY)),
            Some(length) if length.is_finite() => {
                let min_across = cross_measure(layout, Some(0.0));

                length.max(min_across)
            }
            _ => cross_measure(layout, None),
        };

        match axis {
            Axis::Horizontal => Size::new(along_size, across_size),
            Axis::Vertical => Size::new(across_size, along_size),
        }
    }

    fn arrange(&mut self, layout: &mut Layout<'_>, id: ElementId, bounds: Rect, _: ProposedSize) {
        let axis = self.shared.borrow().axis;
        let dividers = self.shared.borrow().dividers.clone();
        let panes: Vec<ElementId> = layout
            .layout_children(id)
            .into_iter()
            .filter(|child| !dividers.contains(child))
            .collect();
        let across = along(
            match axis {
                Axis::Horizontal => Axis::Vertical,
                Axis::Vertical => Axis::Horizontal,
            },
            bounds.size(),
        );

        // A pane that goes is forgotten, and one that comes starts at its ideal size.
        let mut state = self.shared.borrow_mut();

        state.preferred.retain(|pane, _| panes.contains(pane));
        state.panes = panes;
        state.across = across;

        state.read_given(layout, across);

        for pane in state.panes.clone() {
            if let std::collections::hash_map::Entry::Vacant(entry) = state.preferred.entry(pane) {
                entry.insert(limits(layout, axis, pane, Some(across)).ideal);
            }
        }

        let room = along(axis, bounds.size()) - state.lines();
        let sizes = state.resolve(layout, room, Some(across));
        let thickness = state.look.thickness;
        let mut position = match axis {
            Axis::Horizontal => bounds.x,
            Axis::Vertical => bounds.y,
        };

        for (index, size) in sizes.iter().enumerate() {
            let rect = match axis {
                Axis::Horizontal => Rect::new(position, bounds.y, *size, bounds.height),
                Axis::Vertical => Rect::new(bounds.x, position, bounds.width, *size),
            };

            layout.place(
                state.panes[index],
                Point::new(rect.x, rect.y),
                proposal(axis, Some(*size), Some(across)),
            );

            position += size;

            if let Some(divider) = state.dividers.get(index) {
                let start = position - GRAB;
                let origin = match axis {
                    Axis::Horizontal => Point::new(start, bounds.y),
                    Axis::Vertical => Point::new(bounds.x, start),
                };

                layout.place(
                    *divider,
                    origin,
                    proposal(axis, Some(thickness + 2.0 * GRAB), Some(across)),
                );

                position += thickness;
            }
        }

        state.sizes = sizes;

        // There is a divider between each two panes: the dividers are made and ended outside the
        // layout.
        if state.dividers.len() != state.panes.len().saturating_sub(1) {
            drop(state);
            layout.request_sync(id);
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let (axis, panes, dividers) = {
            let state = self.shared.borrow();

            (state.axis, state.panes.clone(), state.dividers.clone())
        };
        let split_frame = layout.frame_of(id);

        // Each pane is clipped to its drawn frame along the main axis and the split view's drawn
        // cross-axis bounds so animations stay aligned with what is painted.
        for pane in &panes {
            let frame = layout.frame_of(*pane);
            let clip = match axis {
                Axis::Horizontal => {
                    Rect::new(frame.x, split_frame.y, frame.width, split_frame.height)
                }
                Axis::Vertical => {
                    Rect::new(split_frame.x, frame.y, split_frame.width, frame.height)
                }
            };
            let mut inside = list.scratch();

            layout.paint(*pane, &mut inside);
            list.absorb(&inside);
            list.hold_rings_of(&mut inside, clip, Point::default());
            list.commands.push(Command::Clip(Clip {
                rect: clip,
                radii: CornerRadii::default(),
                children: inside.commands,
            }));
        }

        // A pane that is going is drawn where it is, uncut, behind the dividers.
        layout.paint_exiting(id, list);

        // The dividers are over the panes, which they reach into.
        for divider in dividers {
            layout.paint(divider, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        let (axis, panes, dividers) = {
            let state = self.shared.borrow();

            (state.axis, state.panes.clone(), state.dividers.clone())
        };
        let split_frame = layout.frame_of(id);

        for divider in dividers {
            if layout.hit_test(divider, point, path) {
                return true;
            }
        }

        panes.iter().any(|pane| {
            let frame = layout.frame_of(*pane);
            let share = match axis {
                Axis::Horizontal => {
                    Rect::new(frame.x, split_frame.y, frame.width, split_frame.height)
                }
                Axis::Vertical => {
                    Rect::new(split_frame.x, frame.y, split_frame.width, frame.height)
                }
            };

            contains(share, point) && layout.hit_test(*pane, point, path)
        })
    }
}

struct SplitNode {
    axis: Axis,
    panes: Vec<View>,
    options: SplitViewOptions,
}

impl ViewNode for SplitNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let look = DividerLook {
            thickness: self.options.thickness.max(0.0),
            active_thickness: self.options.active_thickness,
            color: Color::CLEAR,
            active: Color::CLEAR,
        };
        // The sizes that panes were given are read as they are laid out: when one changes, they are laid out again.
        let element: Rc<Cell<Option<ElementId>>> = Rc::default();
        let (tree, slot) = (context.tree().downgrade(), element.clone());
        let reads = tracker(move || {
            if let (Some(id), Some(tree)) = (slot.get(), tree.upgrade()) {
                tree.invalidate_layout(id);
            }
        });
        let shared: Shared = Rc::new(RefCell::new(SplitState {
            axis: self.axis,
            look,
            panes: Vec::new(),
            dividers: Vec::new(),
            preferred: HashMap::new(),
            given: HashMap::new(),
            reads,
            sizes: Vec::new(),
            drag_sizes: Vec::new(),
            across: 0.0,
            id: None,
            tree: Some(context.tree().downgrade()),
            environment: context.environment().clone(),
        }));
        let id = context.tree().insert(SplitElement {
            shared: shared.clone(),
        });

        shared.borrow_mut().id = Some(id);
        element.set(Some(id));

        // The look of the dividers follows the environment.
        context.bind_as(
            id,
            "divider",
            self.options.divider.clone(),
            |element: &mut SplitElement, color| {
                element.shared.borrow_mut().look.color = color;

                Change::Paint
            },
        );
        context.bind_as(
            id,
            "active_divider",
            self.options.active_divider.clone().unwrap_or_else(|| {
                Prop::from_environment(|environment| environment.get::<TintKey>())
            }),
            |element: &mut SplitElement, color| {
                element.shared.borrow_mut().look.active = color;

                Change::Paint
            },
        );

        crate::view::update::watch_owned_children(context, id);

        for pane in &self.panes {
            let pane = pane.lower_owned(context);

            context.tree().attach(id, pane);
        }

        // Dividers are made, or ended, after a layout that finds there are too few or too many.
        let tree = context.tree().downgrade();
        let weak = Rc::downgrade(&shared);

        context.tree().register_sync(
            id,
            Rc::new(move || {
                if let (Some(shared), Some(tree)) = (weak.upgrade(), tree.upgrade()) {
                    let environment = shared.borrow().environment.clone();

                    fit_dividers(&tree, id, &shared, &environment);
                }
            }),
        );

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<SplitNode>()) else {
            return false;
        };

        if self.axis != old.axis || self.panes.len() != old.panes.len() {
            return false;
        }

        let Some(shared) = context
            .tree()
            .with_kind_mut(id, |element: &mut SplitElement| element.shared.clone())
        else {
            return false;
        };

        let (dividers, thickness_changed, active_changed) = {
            let mut s = shared.borrow_mut();
            let thickness = self.options.thickness.max(0.0);
            let active_thickness = self.options.active_thickness;
            let thickness_changed = s.look.thickness.to_bits() != thickness.to_bits();
            let active_changed = s.look.active_thickness.to_bits() != active_thickness.to_bits();

            s.look.thickness = thickness;
            s.look.active_thickness = active_thickness;
            s.environment = context.environment().clone();

            (s.dividers.clone(), thickness_changed, active_changed)
        };

        let pane_elements: Vec<ElementId> = context
            .tree()
            .children(id)
            .into_iter()
            .filter(|child| !dividers.contains(child))
            .collect();

        if pane_elements.len() != self.panes.len() {
            return false;
        }

        for divider in &dividers {
            let env = context.environment().clone();

            context
                .tree()
                .with_kind_mut(*divider, |element: &mut DividerElement| {
                    element.binding.environment = env;
                });
        }

        if thickness_changed {
            context.tree().invalidate_layout(id);
        } else if active_changed {
            context.tree().invalidate_paint(id);
        }

        let mut ok =
            context.rebind::<SplitElement, Color>(id, "divider", self.options.divider.clone());
        ok &= context.rebind::<SplitElement, Color>(
            id,
            "active_divider",
            self.options.active_divider.clone().unwrap_or_else(|| {
                Prop::from_environment(|environment| environment.get::<TintKey>())
            }),
        );

        if !ok {
            return false;
        }

        for ((new_pane, old_pane), pane_el) in self.panes.iter().zip(&old.panes).zip(pane_elements)
        {
            let slot = context
                .tree()
                .children(id)
                .iter()
                .position(|child| *child == pane_el);

            new_pane.update_child(old_pane, id, pane_el, context);

            // Preserve user-dragged preferred size if the pane replaced its root element.
            if let Some(next_el) =
                slot.and_then(|idx| context.tree().children(id).get(idx).copied())
                && next_el != pane_el
            {
                let mut s = shared.borrow_mut();

                if let Some(size) = s.preferred.remove(&pane_el) {
                    s.preferred.insert(next_el, size);
                }
            }
        }

        true
    }
}

/// Makes or ends dividers until there is one between each two panes.
fn fit_dividers(tree: &TreeRef, id: ElementId, shared: &Shared, environment: &EnvironmentValues) {
    let wanted = shared.borrow().panes.len().saturating_sub(1);

    loop {
        let have = shared.borrow().dividers.len();

        if have == wanted {
            break;
        }

        if have > wanted {
            let divider = shared.borrow_mut().dividers.pop();

            if let Some(divider) = divider {
                tree.remove(divider);
            }

            continue;
        }

        let flags = Rc::new(DividerFlags::default());
        let binding = EventBinding {
            handler: handler_ref(DividerHandler {
                shared: shared.clone(),
                index: have,
                flags: flags.clone(),
                start: 0.0,
                touch: AxisDragTracker::default(),
            }),
            enabled: true,
            filtered: false,
            environment: environment.clone(),
        };
        let divider = tree.insert(DividerElement {
            shared: shared.clone(),
            flags,
            binding,
        });

        tree.attach(id, divider);
        shared.borrow_mut().dividers.push(divider);
    }

    tree.invalidate_layout(id);
}

/// Says what size a view keeps as a pane.
struct PaneSizeModifier(Binding<Option<f32>>);

impl LayoutModifier for PaneSizeModifier {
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

    fn pane_size(&self) -> Option<Binding<Option<f32>>> {
        Some(self.0)
    }
}

/// The modifiers that say what a split view is to do with a pane.
#[crate::dot_helpers]
pub trait PaneExt: IntoView + Sized {
    /// The size of the view as a pane of an [`HSplitView`] (its width) or a [`VSplitView`] (its height), in points.
    /// None is its ideal size. Dragging a divider writes the sizes of the panes on both sides of it, so an app can
    /// save them and give them back, and setting it moves the dividers.
    ///
    /// It is the size that the pane has when there is room for it: it is held to what the pane can be, and what the
    /// window gains or loses goes to a pane as [`HSplitView`] says, without being written. A pane that is hidden by
    /// an `If` and shown again has the size that it had.
    fn pane_size(self, size: impl IntoBinding<Option<f32>>) -> View {
        self.layout_modifier(PaneSizeModifier(size.into_binding()))
    }
}

impl<V: IntoView> PaneExt for V {}

macro_rules! split_view {
    ($name:ident, $axis:expr, $doc:literal) => {
        #[doc = $doc]
        #[derive(Default)]
        pub struct $name {
            panes: Vec<View>,
            options: SplitViewOptions,
        }

        #[crate::dot_helpers]
        impl $name {
            pub fn new() -> Self {
                Self::default()
            }

            /// Adds a pane after the others.
            pub fn pane(mut self, pane: impl IntoView) -> Self {
                self.panes.push(pane.into_view());

                self
            }

            pub fn options(mut self, options: SplitViewOptions) -> Self {
                self.options = options;

                self
            }

            /// How the dividers look: `.dividers(|o| o.divider(Color::CLEAR).thickness(0))`.
            pub fn dividers(
                mut self,
                options: impl FnOnce(SplitViewOptions) -> SplitViewOptions,
            ) -> Self {
                self.options = options(self.options);

                self
            }
        }

        impl IntoView for $name {
            fn into_view(self) -> View {
                View::new(SplitNode {
                    axis: $axis,
                    panes: self.panes,
                    options: self.options,
                })
            }
        }
    };
}

split_view!(
    HSplitView,
    Axis::Horizontal,
    "Panes from left to right, with a divider between each two that can be dragged. A pane is at \
     its ideal size at first, and then where it was dragged; what the window gains or loses goes \
     to the pane with the highest layout priority, and to the last of equals, up to what it can \
     be. [`PaneExt::pane_size`] reads and sets the size of a pane."
);
split_view!(
    VSplitView,
    Axis::Vertical,
    "Panes from top to bottom: like [`HSplitView`], turned."
);

/// How wide a column of a navigation split view is: at least `min`, at most `max`, and `ideal`
/// before it is dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColumnWidth {
    pub min: f32,
    pub ideal: f32,
    pub max: f32,
}

impl ColumnWidth {
    pub const fn new(min: f32, ideal: f32, max: f32) -> Self {
        Self { min, ideal, max }
    }
}

/// How a navigation split view is made.
#[derive(Clone)]
pub struct NavigationSplitViewOptions {
    /// Whether the sidebar shows; unset, it always does.
    pub sidebar_visible: Option<Prop<bool>>,
    /// How the sidebar comes and goes, when `sidebar_visible` changes inside `with_animation`:
    /// by default it slides out to the leading edge and in from it.
    pub sidebar_transition: Transition,
    /// What is behind the sidebar; clear for nothing.
    pub sidebar_background: Prop<ShapeStyle>,
    pub sidebar_width: ColumnWidth,
    /// Only for the form with three columns.
    pub content_width: ColumnWidth,
    /// An ideal width of 0 is the rest of the width.
    pub detail_width: ColumnWidth,
    pub dividers: SplitViewOptions,
}

impl Default for NavigationSplitViewOptions {
    fn default() -> Self {
        Self {
            sidebar_visible: None,
            sidebar_transition: Transition::slide_to(Edges::LEADING),
            sidebar_background: ThemeColor::Surface.into_prop(),
            sidebar_width: ColumnWidth {
                min: 180.0,
                ideal: 240.0,
                max: 360.0,
            },
            content_width: ColumnWidth {
                min: 220.0,
                ideal: 300.0,
                max: 480.0,
            },
            detail_width: ColumnWidth {
                min: 200.0,
                ideal: 0.0,
                max: f32::INFINITY,
            },
            dividers: SplitViewOptions::default(),
        }
    }
}

fn column(content: View, width: ColumnWidth) -> View {
    content.frame_flexible(
        FlexibleFrameOptions::default()
            .min_width(width.min)
            .ideal_width(width.ideal)
            .max_width(width.max)
            .max_height(f32::INFINITY)
            .alignment(Alignment::TOP_LEADING),
    )
}

fn sidebar_column(sidebar: View, options: &NavigationSplitViewOptions) -> View {
    let column =
        column(sidebar, options.sidebar_width).background(options.sidebar_background.clone());

    match &options.sidebar_visible {
        // Hidden: the other columns have its width.
        Some(visible) => crate::view::branch::If::new(
            visible.clone(),
            column.transition(options.sidebar_transition),
        )
        .into_view(),
        None => column,
    }
}

/// The rest of the width, from its ideal if it has one: it takes size changes first.
fn detail_column(detail: View, width: ColumnWidth) -> View {
    let mut options = FlexibleFrameOptions::default()
        .min_width(width.min)
        .max_width(width.max)
        .max_height(f32::INFINITY);

    if width.ideal > 0.0 {
        options = options.ideal_width(width.ideal);
    }

    detail.frame_flexible(options).layout_priority(1.0)
}

/// A sidebar and a detail side by side, or a sidebar, a content column and a detail, in resizable
/// columns.
#[derive(Default)]
pub struct NavigationSplitView {
    columns: Vec<View>,
    options: NavigationSplitViewOptions,
}

#[crate::dot_helpers]
impl NavigationSplitView {
    /// A sidebar and a detail.
    pub fn new(sidebar: impl IntoView, detail: impl IntoView) -> Self {
        Self::default().columns(vec![sidebar.into_view(), detail.into_view()])
    }

    /// A sidebar, a content column and a detail.
    pub fn three_column(
        sidebar: impl IntoView,
        content: impl IntoView,
        detail: impl IntoView,
    ) -> Self {
        Self::default().columns(vec![
            sidebar.into_view(),
            content.into_view(),
            detail.into_view(),
        ])
    }

    /// The columns, from the sidebar: two or three, or showing it is a usage error.
    pub fn columns(mut self, columns: Vec<View>) -> Self {
        self.columns = columns;

        self
    }

    /// All the options at once.
    pub fn options(mut self, options: NavigationSplitViewOptions) -> Self {
        self.options = options;

        self
    }

    /// Shows the sidebar while `visible` is true and hides it, with the other columns taking its width,
    /// while it is false.
    pub fn sidebar_visible(mut self, visible: impl IntoProp<bool>) -> Self {
        self.options.sidebar_visible = Some(visible.into_prop());

        self
    }

    /// How the sidebar comes and goes: by default it slides out to the leading edge and the other
    /// columns take its width.
    pub fn sidebar_transition(mut self, transition: impl Into<Transition>) -> Self {
        self.options.sidebar_transition = transition.into();

        self
    }

    /// What is behind the sidebar; clear for nothing.
    pub fn sidebar_background(mut self, style: impl IntoProp<ShapeStyle>) -> Self {
        self.options.sidebar_background = style.into_prop();

        self
    }

    pub fn sidebar_width(mut self, width: ColumnWidth) -> Self {
        self.options.sidebar_width = width;

        self
    }

    /// For the form with three columns only.
    pub fn content_width(mut self, width: ColumnWidth) -> Self {
        self.options.content_width = width;

        self
    }

    /// An ideal width of 0 is the rest of the width.
    pub fn detail_width(mut self, width: ColumnWidth) -> Self {
        self.options.detail_width = width;

        self
    }

    /// How the dividers look: `.dividers(|o| o.divider(Color::CLEAR).thickness(0))`.
    pub fn dividers(mut self, options: impl FnOnce(SplitViewOptions) -> SplitViewOptions) -> Self {
        self.options.dividers = options(self.options.dividers);

        self
    }
}

impl IntoView for NavigationSplitView {
    /// Throws a usage error unless there are two or three columns.
    fn into_view(self) -> View {
        let options = self.options;
        let mut columns = self.columns.into_iter();

        match (
            columns.next(),
            columns.next(),
            columns.next(),
            columns.next(),
        ) {
            (Some(sidebar), Some(detail), None, None) => HSplitView::new()
                .options(options.dividers.clone())
                .pane(sidebar_column(sidebar, &options))
                .pane(detail_column(detail, options.detail_width))
                .into_view(),
            (Some(sidebar), Some(content), Some(detail), None) => HSplitView::new()
                .options(options.dividers.clone())
                .pane(sidebar_column(sidebar, &options))
                .pane(column(content, options.content_width))
                .pane(detail_column(detail, options.detail_width))
                .into_view(),
            (first, second, third, fourth) => {
                let count = [first, second, third, fourth]
                    .iter()
                    .filter(|column| column.is_some())
                    .count();

                throw_usage(format!(
                    "NavigationSplitView takes two or three columns (got {count}{})",
                    if count == 4 { " or more" } else { "" }
                ))
            }
        }
    }
}

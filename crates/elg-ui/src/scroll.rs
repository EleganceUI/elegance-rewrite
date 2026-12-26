//! The scroll view: content that is larger than the room it has, shown through it and moved by the
//! wheel, the keys, the scroll bars, and what takes focus.

use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::events::callback;
use crate::events::target::{EventBinding, HandlerRef};
use crate::events::{
    EventHandler, EventResult, GestureOptions, GesturePriority, GestureRecognizer, HoverDelay,
    KeyEvent, KeyKind, PointerEvent, PointerKind, ScrollEvent, contains,
};
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::styles::theme::ThemeColor;
use crate::tree::{Change, ElementId, ElementKind, TreeRef, WeakTreeRef};
use crate::view::foreach::{IntoItemKey, ItemKey};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::{
    Animated, Animation, ScrollMotion, VelocityTracker, frame_time, rubber_band, unrubber_band,
};
use elg_geometry::{Axis, CornerRadii, Point, ProposedSize, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_platform::{GesturePhase, Key, PointerButton, PointerSource};
use elg_reactive::{DeferEffects, State, without_scope};
use elg_render::display::{Command, RectCommand, Scroll};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// What an arrow key scrolls.
const LINE: f32 = 40.0;
/// How much room is left around what is scrolled into sight.
const REVEAL_MARGIN: f32 = 8.0;
/// The space between a scroll bar and the edge.
const BAR_INSET: f32 = 2.0;
const BAR_THICKNESS: f32 = 6.0;
const MIN_THUMB: f32 = 24.0;
/// Extra room to grab a thumb in.
const THUMB_GRAB_SLOP: f32 = 4.0;
/// How opaque a scroll bar is when it shows fully.
const INDICATOR_ALPHA: f32 = 0.55;
/// How far a finger must drag before taking over as a scroll gesture (points).
const TOUCH_SCROLL_SLOP: f32 = 8.0;
/// Coasting speed above which touching down catches the scroll without clicking content (pt/s).
const CATCH_SPEED: f32 = 60.0;

/// Which ways a scroll view scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAxes {
    Vertical,
    Horizontal,
    Both,
}

impl ScrollAxes {
    fn scrolls(self, axis: Axis) -> bool {
        matches!(
            (self, axis),
            (Self::Both, _)
                | (Self::Vertical, Axis::Vertical)
                | (Self::Horizontal, Axis::Horizontal)
        )
    }
}

/// The current motion phase of a [`ScrollView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollPhase {
    /// Not scrolling or animating.
    #[default]
    Idle,
    /// Actively driven by direct user input (touch drag, scrollbar drag, or trackpad gesture).
    Dragging,
    /// Gliding, decelerating, or settling onto a snap target after input ended.
    Coasting,
    /// Overscrolled past content bounds and springing back toward valid bounds.
    Bouncing,
}

/// Snapshot of a [`ScrollView`]'s live offset, velocity, viewport, content size, and phase.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScrollMetrics {
    /// Current drawn scroll offset in points (may extend past `0..=max` during rubber-band overscroll).
    pub offset: Point,
    /// Current scroll velocity in points per second along each axis.
    pub velocity: Point,
    /// Current viewport size in points.
    pub viewport_size: Size,
    /// Current laid-out content size in points.
    pub content_size: Size,
    /// Current scroll motion phase.
    pub phase: ScrollPhase,
}

/// Inputs passed to a custom snap callback when choosing a resting scroll offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollSnapRequest {
    /// Current scroll offset when snapping is evaluated.
    pub current_offset: Point,
    /// Projected natural resting offset from momentum decay or scroll delta.
    pub projected_offset: Point,
    /// Release velocity in points per second (zero for wheel or static release).
    pub velocity: Point,
    /// Size of the scroll viewport in points.
    pub viewport_size: Size,
    /// Size of the laid-out scroll content in points.
    pub content_size: Size,
}

/// How a [`ScrollView`] snaps its resting offset after scrolling ends.
#[derive(Clone, Default)]
pub enum ScrollSnapBehavior {
    /// Free scrolling with no snap alignment.
    #[default]
    None,
    /// Snaps to whole multiples of the viewport size along each scrollable axis.
    Paging,
    /// Snaps to fixed multiples of the given step size (in points) along each scrollable axis.
    Step(f32),
    /// Snaps to leading edges of child items, or descendants marked with `.scroll_target()`.
    ViewAligned,
    /// Chooses a custom target offset from the projected resting state.
    Custom(Rc<dyn Fn(ScrollSnapRequest) -> Point>),
}

impl ScrollSnapBehavior {
    /// Creates a custom snap behavior backed by `choose`.
    pub fn custom(choose: impl Fn(ScrollSnapRequest) -> Point + 'static) -> Self {
        Self::Custom(Rc::new(choose))
    }

    fn is_active(&self) -> bool {
        !matches!(self, Self::None)
    }
}

impl std::fmt::Debug for ScrollSnapBehavior {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => formatter.write_str("None"),
            Self::Paging => formatter.write_str("Paging"),
            Self::Step(step) => formatter.debug_tuple("Step").field(step).finish(),
            Self::ViewAligned => formatter.write_str("ViewAligned"),
            Self::Custom(_) => formatter.write_str("Custom(..)"),
        }
    }
}

/// What a scroll position was asked to do.
#[derive(Debug, Clone, PartialEq)]
enum Request {
    Top {
        animated: bool,
    },
    End {
        animated: bool,
    },
    Offset {
        offset: Point,
        animated: bool,
    },
    /// The item of a lazy list with this key to the top, aimed at again for a few layouts, as the
    /// sizes of the items above it become known.
    Item {
        key: ItemKey,
        settle: u32,
    },
}

/// What a lazy list or pinned section header asks of the scroll view around it.
pub(crate) trait ScrollInfo {
    /// What shows of the content, in the space that the content is laid out in.
    fn visible_rect(&self) -> Rect;

    /// What shows of the content right now as drawn (using the live drawn viewport and live
    /// animated or overscrolled offset), in the space that the content is laid out in.
    fn drawn_visible_rect(&self) -> Rect;

    /// Has the list `id` laid out again whenever what shows changes.
    fn watch(&self, id: ElementId);

    /// Stops watching `id` when the lazy list unmounts.
    fn unwatch(&self, id: ElementId);

    /// Moves what shows by `delta` along `axis`, so that a view whose items above it changed size
    /// stays where it is. Returns whether it did.
    fn anchor_shift(&self, axis: Axis, delta: f32) -> bool;

    /// Whether this scroll view (or an ancestor) can scroll along `axis`.
    fn can_scroll_axis(&self, axis: Axis) -> bool;
}

/// The scroll view that the views below are in, for the lazy lists among them.
pub(crate) struct ScrollInfoKey;

impl EnvironmentKey for ScrollInfoKey {
    type Value = Option<Rc<dyn ScrollInfo>>;

    const NAME: &'static str = "elg.scroll_info";

    fn default_value(_: &EnvironmentValues) -> Self::Value {
        None
    }
}

impl ScrollInfo for RefCell<ScrollState> {
    /// What shows where the view is heading, so that what it glides over is made too.
    fn visible_rect(&self) -> Rect {
        let state = self.borrow();

        Rect::new(
            state.viewport.x + state.target.x,
            state.viewport.y + state.target.y,
            state.viewport.width,
            state.viewport.height,
        )
    }

    fn drawn_visible_rect(&self) -> Rect {
        let state = self.borrow();
        let offset = state.offset();
        let viewport = state.drawn_viewport;

        Rect::new(
            viewport.x + offset.x,
            viewport.y + offset.y,
            viewport.width,
            viewport.height,
        )
    }

    fn watch(&self, id: ElementId) {
        let mut state = self.borrow_mut();

        if !state.lists.contains(&id) {
            state.lists.push(id);
        }
    }

    fn unwatch(&self, id: ElementId) {
        self.borrow_mut().lists.retain(|list| *list != id);
    }

    fn anchor_shift(&self, axis: Axis, delta: f32) -> bool {
        let mut state = self.borrow_mut();
        let current = if axis == Axis::Vertical {
            state.target.y
        } else {
            state.target.x
        };

        // At the start, items put before the first one come into view and do not push it down.
        if !state.scrolls(axis) || current <= 0.5 {
            return false;
        }

        if axis == Axis::Vertical {
            // Following the end instead.
            if state.sticks_to_end && state.pinned {
                return false;
            }

            state.target.y += delta;
            state.offset_y.shift(delta);
            state.raw_touch_offset.y += delta;
            state.motion_y.shift(delta);

            if let Some(overscroll) = &mut state.overscroll {
                overscroll.y += delta;
            }
        } else {
            state.target.x += delta;
            state.offset_x.shift(delta);
            state.raw_touch_offset.x += delta;
            state.motion_x.shift(delta);

            if let Some(overscroll) = &mut state.overscroll {
                overscroll.x += delta;
            }
        }

        state.tell_offset();

        true
    }

    fn can_scroll_axis(&self, axis: Axis) -> bool {
        let state = self.borrow();
        let max = state.max_offset();
        let own = match axis {
            Axis::Horizontal => state.scrolls(Axis::Horizontal) && max.x > 0.5,
            Axis::Vertical => state.scrolls(Axis::Vertical) && max.y > 0.5,
        };

        own || state
            .parent_scroll
            .as_ref()
            .and_then(Weak::upgrade)
            .is_some_and(|parent| parent.can_scroll_axis(axis))
    }
}

/// Scrolls a scroll view from code, and says where it is: make one, give it to the scroll view, and call
/// it from event handlers. Copies are of the same scroll view.
#[derive(Clone, Default)]
pub struct ScrollPosition {
    target: Rc<RefCell<Target>>,
}

struct Target {
    state: Option<Weak<RefCell<ScrollState>>>,
    request: Option<Request>,
    /// Where the scroll view is heading, for what reads it.
    offset: State<Point>,
    /// Current drawn offset, including mid-glide position and rubber-band overscroll.
    visual_offset: State<Point>,
    /// Current motion phase.
    phase: State<ScrollPhase>,
    /// Current scroll velocity in points per second.
    velocity: State<Point>,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            state: None,
            request: None,
            // These last as long as the position, which a scope need not own.
            offset: without_scope(|| State::new(Point::default())),
            visual_offset: without_scope(|| State::new(Point::default())),
            phase: without_scope(|| State::new(ScrollPhase::Idle)),
            velocity: without_scope(|| State::new(Point::default())),
        }
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        self.offset.dispose();
        self.visual_offset.dispose();
        self.phase.dispose();
        self.velocity.dispose();
    }
}

impl ScrollPosition {
    pub fn new() -> Self {
        Self::default()
    }

    /// Scrolls to the top, keeping the horizontal offset. It is done in the next layout of the scroll
    /// view; before it is built, in its first.
    pub fn scroll_to_top(&self, animated: bool) {
        self.ask(Request::Top { animated });
    }

    /// Scrolls the item of a lazy list inside it, which has this key, to the top, without gliding.
    /// Nothing happens if no list inside has the key.
    pub fn scroll_to(&self, key: impl IntoItemKey) {
        self.ask(Request::Item {
            key: key.into_item_key(),
            settle: 4,
        });
    }

    /// Scrolls to the end, keeping the horizontal offset.
    pub fn scroll_to_end(&self, animated: bool) {
        self.ask(Request::End { animated });
    }

    /// Scrolls so that `offset` of the content, in points from its top left corner, is at the top left of
    /// the view, or as near to that as it scrolls. What a lazy list above it has not made yet is as long as
    /// the list estimates: to come back to a row of one, use [`scroll_to`](Self::scroll_to).
    pub fn scroll_to_offset(&self, offset: Point, animated: bool) {
        self.ask(Request::Offset { offset, animated });
    }

    /// How far the scroll view is scrolled, in points; while it glides, where it will come to rest. Reading
    /// it depends on it. It is zero until the scroll view is laid out, and stays as it was once that is gone.
    pub fn offset(&self) -> Point {
        let offset = self.target.borrow().offset;

        offset.get()
    }

    /// The live drawn scroll offset in points, including animated glide progress and rubber-band
    /// overscroll past content bounds. Reading it subscribes to updates.
    pub fn visual_offset(&self) -> Point {
        let offset = self.target.borrow().visual_offset;

        offset.get()
    }

    /// The current motion phase of the scroll view. Reading it subscribes to updates.
    pub fn phase(&self) -> ScrollPhase {
        let phase = self.target.borrow().phase;

        phase.get()
    }

    /// The current scroll velocity in points per second along each axis. Reading it subscribes to
    /// updates.
    pub fn velocity(&self) -> Point {
        let velocity = self.target.borrow().velocity;

        velocity.get()
    }

    fn ask(&self, request: Request) {
        let state = {
            let mut target = self.target.borrow_mut();

            target.request = Some(request);
            target.state.as_ref().and_then(Weak::upgrade)
        };

        // The view that asks to be laid out again, if it is there.
        if let Some(state) = state {
            let (tree, id) = {
                let state = state.borrow();

                (state.tree.as_ref().and_then(WeakTreeRef::upgrade), state.id)
            };

            if let (Some(tree), Some(id)) = (tree, id) {
                tree.invalidate_layout(id);
            }
        }
    }
}

type PhaseCallback = Rc<dyn Fn((ScrollPhase, ScrollPhase))>;
type MetricsCallback = Rc<dyn Fn(&ScrollMetrics)>;

/// Content that is shown through a window of its own, which is all the room that the scroll view is
/// offered: the content has its ideal size along the axes that scroll, and what is offered across.
/// The wheel, a touch pad, the keys that the view in focus does not take (the arrows, Page Up and Down,
/// Home and End), dragging the scroll bars, and Tab to a view that is out of sight scroll it.
pub struct ScrollView {
    content: View,
    axes: ScrollAxes,
    shows_indicators: Prop<bool>,
    sticks_to_end: Prop<bool>,
    position: Option<ScrollPosition>,
    snap_behavior: ScrollSnapBehavior,
    on_phase_change: Option<PhaseCallback>,
    on_scroll_change: Option<MetricsCallback>,
}

#[crate::dot_helpers]
impl ScrollView {
    /// A scroll view that scrolls up and down.
    pub fn new(content: impl IntoView) -> Self {
        Self {
            content: content.into_view(),
            axes: ScrollAxes::Vertical,
            shows_indicators: Prop::Value(true),
            sticks_to_end: Prop::Value(false),
            position: None,
            snap_behavior: ScrollSnapBehavior::None,
            on_phase_change: None,
            on_scroll_change: None,
        }
    }

    /// What it scrolls, instead of what it was made with.
    pub fn content(mut self, content: impl IntoView) -> Self {
        self.content = content.into_view();

        self
    }

    pub fn axes(mut self, axes: impl Into<ScrollAxes>) -> Self {
        let axes = axes.into();

        self.axes = axes;

        self
    }

    /// Whether scroll bars show, while it scrolls or the pointer is over it; they do by default.
    pub fn shows_indicators(mut self, shows: impl IntoProp<bool>) -> Self {
        self.shows_indicators = shows.into_prop();

        self
    }

    /// For logs: it starts at the end, and while it is scrolled to the end it stays there as the
    /// content grows, without animating. Scrolled back, it stays where it is.
    pub fn sticks_to_end(mut self, sticks: impl IntoProp<bool>) -> Self {
        self.sticks_to_end = sticks.into_prop();

        self
    }

    /// A position to scroll it from code with.
    pub fn position(mut self, position: ScrollPosition) -> Self {
        self.position = Some(position);

        self
    }

    /// How the scroll view snaps its resting offset after wheel, trackpad, touch, or bar scrolling.
    pub fn snap_behavior(mut self, behavior: impl Into<ScrollSnapBehavior>) -> Self {
        self.snap_behavior = behavior.into();

        self
    }

    /// Runs `action` with `(previous_phase, new_phase)` whenever the scroll motion phase changes.
    pub fn on_scroll_phase_change(
        mut self,
        mut action: impl FnMut(ScrollPhase, ScrollPhase) + 'static,
    ) -> Self {
        self.on_phase_change = Some(callback::action_of(move |(old, new)| action(old, new)));

        self
    }

    /// Runs `action` with live scroll metrics whenever the drawn offset, velocity, or phase changes.
    pub fn on_scroll_change(mut self, action: impl FnMut(&ScrollMetrics) + 'static) -> Self {
        self.on_scroll_change = Some(callback::action_with(action));

        self
    }
}

impl IntoView for ScrollView {
    fn into_view(self) -> View {
        View::new(self)
    }
}

/// What is known of a scroll view where its handler and its element both need it.
struct ScrollState {
    axes: ScrollAxes,
    shows_indicators: bool,
    sticks_to_end: bool,
    snap_behavior: ScrollSnapBehavior,
    /// Where it was laid out, and the size of the content then.
    viewport: Rect,
    /// Drawn viewport frame during paint and hit testing (differs from `viewport` while animating).
    drawn_viewport: Rect,
    content_size: Size,
    /// Where the offset is heading.
    target: Point,
    offset_x: Animated<f32>,
    offset_y: Animated<f32>,
    /// How opaque the scroll bars are.
    indicators: Animated<f32>,
    /// It is scrolled to the end, so that a view that sticks to it goes with it.
    pinned: bool,
    hovered: bool,
    /// The scroll bar being dragged, and where the press was and the offset then.
    dragging: Option<Axis>,
    drag_start: Point,
    drag_offset: Point,
    /// Touch-drag scrolling state (finger tracking, momentum coasting, rubber-band overscroll).
    touch_scrolling: bool,
    touch_last: Point,
    raw_touch_offset: Point,
    overscroll: Option<Point>,
    velocity: VelocityTracker,
    /// Phased trackpad scroll gesture tracking.
    trackpad_scrolling: bool,
    trackpad_velocity: VelocityTracker,
    motion_x: ScrollMotion,
    motion_y: ScrollMotion,
    /// Last reported scroll phase, metrics, and velocity estimation sample.
    phase: ScrollPhase,
    last_metrics: ScrollMetrics,
    last_sample_time: Option<f64>,
    last_sample_offset: Point,
    on_phase_change: Option<PhaseCallback>,
    on_scroll_change: Option<MetricsCallback>,
    pending_phase_changes: Vec<(ScrollPhase, ScrollPhase)>,
    pending_metrics: Option<ScrollMetrics>,
    parent_scroll: Option<Weak<dyn ScrollInfo>>,
    id: Option<ElementId>,
    tree: Option<WeakTreeRef>,
    position: Option<ScrollPosition>,
    environment: EnvironmentValues,
    /// The lazy lists inside, which make their rows by what shows.
    lists: Vec<ElementId>,
}

/// The scroll bar of an axis: where it is, and how far the thumb can move.
struct Thumb {
    rect: Rect,
    travel: f32,
}

impl ScrollState {
    fn scrolls(&self, axis: Axis) -> bool {
        self.axes.scrolls(axis)
    }

    /// How far the content can be scrolled along each axis.
    fn max_offset(&self) -> Point {
        Point::new(
            if self.scrolls(Axis::Horizontal) {
                (self.content_size.width - self.viewport.width).max(0.0)
            } else {
                0.0
            },
            if self.scrolls(Axis::Vertical) {
                (self.content_size.height - self.viewport.height).max(0.0)
            } else {
                0.0
            },
        )
    }

    /// Where the offset is now (allowing transient overscroll during touch drag or bounce).
    fn offset(&self) -> Point {
        if let Some(overscroll) = self.overscroll {
            return overscroll;
        }

        let max = self.max_offset();

        Point::new(
            self.offset_x.current().clamp(0.0, max.x),
            self.offset_y.current().clamp(0.0, max.y),
        )
    }

    fn asks_for_frames(&self) -> bool {
        self.offset_x.animating()
            || self.offset_y.animating()
            || self.indicators.animating()
            || self.motion_x.is_active()
            || self.motion_y.is_active()
    }

    fn stop_motion(&mut self) {
        self.motion_x.stop();
        self.motion_y.stop();
        self.overscroll = None;
    }

    /// Advances active momentum coasting / spring snap-back to `now`. Returns whether the visual
    /// offset changed.
    fn step_motion(&mut self, now: f64) -> bool {
        if !self.motion_x.is_active() && !self.motion_y.is_active() {
            return false;
        }

        let max = self.max_offset();
        let before = self.offset();
        let x = self
            .motion_x
            .sample(max.x, now)
            .unwrap_or_else(|| before.x.clamp(0.0, max.x));
        let y = self
            .motion_y
            .sample(max.y, now)
            .unwrap_or_else(|| before.y.clamp(0.0, max.y));
        let next = Point::new(
            if self.scrolls(Axis::Horizontal) {
                x
            } else {
                0.0
            },
            if self.scrolls(Axis::Vertical) { y } else { 0.0 },
        );
        let clamped = Point::new(next.x.clamp(0.0, max.x), next.y.clamp(0.0, max.y));

        self.target = clamped;
        self.offset_x.set(clamped.x, None);
        self.offset_y.set(clamped.y, None);
        self.pinned = clamped.y >= max.y - 0.5;
        self.tell_offset();

        if self.motion_x.is_active() || self.motion_y.is_active() {
            self.overscroll = Some(next);
        } else {
            self.overscroll = None;
            self.fade_indicators();
        }

        next != before
    }

    /// Scrolls to `target`, within the range, gliding there if there is an animation. Returns whether
    /// it moved.
    fn scroll_to(&mut self, target: Point, animation: Option<&Animation>) -> bool {
        self.stop_motion();

        let max = self.max_offset();
        let clamp = |value: f32, max: f32| {
            if value.is_nan() {
                0.0
            } else {
                value.clamp(0.0, max)
            }
        };
        let target = Point::new(clamp(target.x, max.x), clamp(target.y, max.y));

        if target == self.target {
            return false;
        }

        self.target = target;
        self.offset_x.set(target.x, animation);
        self.offset_y.set(target.y, animation);

        if self.touch_scrolling {
            self.raw_touch_offset = target;
        }
        // At the end: it follows the end as the content grows.
        self.pinned = target.y >= max.y - 0.5;
        self.tell_offset();

        true
    }

    /// Tells what reads the offset of the scroll position where the view is heading. The effects of it wait,
    /// as this is called while the state of the view is borrowed.
    fn tell_offset(&self) {
        if let Some(position) = &self.position {
            let offset = position.target.borrow().offset;
            let _later = DeferEffects::new();

            if offset.peek() != self.target {
                offset.set(self.target);
            }
        }
    }

    fn compute_phase(&self) -> ScrollPhase {
        if self.touch_scrolling || self.dragging.is_some() || self.trackpad_scrolling {
            return ScrollPhase::Dragging;
        }

        if self.motion_x.is_bouncing() || self.motion_y.is_bouncing() {
            return ScrollPhase::Bouncing;
        }

        if self.motion_x.is_active()
            || self.motion_y.is_active()
            || self.offset_x.animating()
            || self.offset_y.animating()
        {
            return ScrollPhase::Coasting;
        }

        ScrollPhase::Idle
    }

    fn compute_velocity(&mut self, now: f64, visual: Point, phase: ScrollPhase) -> Point {
        let velocity = if self.touch_scrolling {
            let (vx, vy) = self.velocity.velocity(now);

            Point::new(vx, vy)
        } else if self.trackpad_scrolling {
            let (vx, vy) = self.trackpad_velocity.velocity(now);

            Point::new(vx, vy)
        } else if self.motion_x.is_active() || self.motion_y.is_active() {
            Point::new(self.motion_x.velocity(), self.motion_y.velocity())
        } else if phase != ScrollPhase::Idle {
            match self.last_sample_time {
                Some(prev) if now > prev + 1e-4 => {
                    let dt = (now - prev) as f32;
                    let vx = (visual.x - self.last_sample_offset.x) / dt;
                    let vy = (visual.y - self.last_sample_offset.y) / dt;

                    Point::new(
                        if vx.is_finite() { vx } else { 0.0 },
                        if vy.is_finite() { vy } else { 0.0 },
                    )
                }
                _ => self.last_metrics.velocity,
            }
        } else {
            Point::default()
        };

        self.last_sample_time = Some(now);
        self.last_sample_offset = visual;

        velocity
    }

    /// Updates reactive phase, visual offset, and velocity readers, and queues callback
    /// notifications to be flushed once `ScrollState` (and `Tree`, during paint) is unborrowed.
    fn sync_observation(&mut self, now: f64) {
        let visual = self.offset();
        let phase = self.compute_phase();
        let velocity = self.compute_velocity(now, visual, phase);
        let metrics = ScrollMetrics {
            offset: visual,
            velocity,
            viewport_size: self.drawn_viewport.size(),
            content_size: self.content_size,
            phase,
        };

        if let Some(position) = &self.position {
            let (offset_state, visual_state, phase_state, velocity_state) = {
                let target = position.target.borrow();

                (
                    target.offset,
                    target.visual_offset,
                    target.phase,
                    target.velocity,
                )
            };
            let _later = DeferEffects::new();

            if offset_state.peek() != self.target {
                offset_state.set(self.target);
            }
            if visual_state.peek() != visual {
                visual_state.set(visual);
            }
            if phase_state.peek() != phase {
                phase_state.set(phase);
            }
            if velocity_state.peek() != velocity {
                velocity_state.set(velocity);
            }
        }

        if phase != self.phase {
            let old = self.phase;

            self.phase = phase;
            self.pending_phase_changes.push((old, phase));
        }

        let changed = metrics.offset != self.last_metrics.offset
            || metrics.phase != self.last_metrics.phase
            || (metrics.velocity.x - self.last_metrics.velocity.x).abs() > 0.01
            || (metrics.velocity.y - self.last_metrics.velocity.y).abs() > 0.01;

        if changed {
            self.last_metrics = metrics;
            self.pending_metrics = Some(metrics);
        }
    }

    fn show_indicators(&mut self) {
        self.indicators.set(1.0, None);
    }

    /// Fades the scroll bars out after a pause, unless the pointer is on the view or a bar is held.
    fn fade_indicators(&mut self) {
        if self.hovered
            || self.dragging.is_some()
            || self.touch_scrolling
            || self.trackpad_scrolling
            || self.motion_x.is_active()
            || self.motion_y.is_active()
        {
            return;
        }

        let fade = Animation::ease_out(0.4).delay(0.8);

        self.indicators.set(0.0, Some(&fade));
    }

    fn thumb(&self, axis: Axis, viewport: Rect) -> Option<Thumb> {
        let vertical = axis == Axis::Vertical;
        let (view, content) = if vertical {
            (viewport.height, self.content_size.height)
        } else {
            (viewport.width, self.content_size.width)
        };

        if !self.shows_indicators || !self.scrolls(axis) || content <= view + 0.5 {
            return None;
        }

        // The corner is left free when both bars show.
        let other = axis == Axis::Horizontal && self.thumb(Axis::Vertical, viewport).is_some();
        let track = view
            - 2.0 * BAR_INSET
            - if other {
                BAR_THICKNESS + BAR_INSET
            } else {
                0.0
            };

        if !track.is_finite() || track <= 0.0 {
            return None;
        }

        let full = (track * view / content)
            .max(MIN_THUMB.min(track))
            .min(track);
        let max = if vertical {
            self.max_offset().y
        } else {
            self.max_offset().x
        };
        let raw_offset = if vertical {
            self.offset().y
        } else {
            self.offset().x
        };
        let overshoot = if raw_offset < 0.0 {
            -raw_offset
        } else if raw_offset > max {
            raw_offset - max
        } else {
            0.0
        };
        let shown_len = (full - overshoot * 0.5)
            .max((MIN_THUMB * 0.5).min(full))
            .min(track);
        let travel = track - shown_len;
        let offset = raw_offset.clamp(0.0, max);
        let position = if max > 0.0 {
            offset / max * travel
        } else {
            0.0
        };
        let rect = if vertical {
            Rect::new(
                viewport.max_x() - BAR_INSET - BAR_THICKNESS,
                viewport.y + BAR_INSET + position,
                BAR_THICKNESS,
                shown_len,
            )
        } else {
            Rect::new(
                viewport.x + BAR_INSET + position,
                viewport.max_y() - BAR_INSET - BAR_THICKNESS,
                shown_len,
                BAR_THICKNESS,
            )
        };

        Some(Thumb { rect, travel })
    }

    /// The scroll bar a point is on, if the bars show.
    fn thumb_at(&self, point: Point, viewport: Rect) -> Option<Axis> {
        // Bars that are hidden do not take clicks from the content.
        if !self.hovered && self.indicators.current() < 0.05 {
            return None;
        }

        [Axis::Vertical, Axis::Horizontal].into_iter().find(|axis| {
            self.thumb(*axis, viewport)
                .is_some_and(|thumb| contains(thumb.rect.inset(-THUMB_GRAB_SLOP), point))
        })
    }

    /// Does what a scroll position was asked, now that sizes are known.
    fn apply_request(&mut self) {
        let Some(position) = self.position.clone() else {
            return;
        };
        let mut target = position.target.borrow_mut();

        // An item is asked of the lists in the arrangement, which has the layout.
        if matches!(target.request, Some(Request::Item { .. })) {
            return;
        }

        let Some(request) = target.request.take() else {
            return;
        };

        drop(target);

        let animation = Animation::smooth(0.45);
        let how = |animated: bool| animated.then_some(&animation);
        let max = self.max_offset();

        match request {
            Request::Top { animated } => {
                self.scroll_to(Point::new(self.target.x, 0.0), how(animated));
            }
            Request::End { animated } => {
                self.scroll_to(Point::new(self.target.x, max.y), how(animated));
            }
            Request::Offset { offset, animated } => {
                self.scroll_to(offset, how(animated));
            }
            // Done where the lists inside can be asked.
            Request::Item { .. } => {}
        }

        self.show_indicators();
        self.fade_indicators();
    }

    /// Scrolls the least that brings `rect`, which is in the scroll view's own space as drawn, into
    /// sight with a margin, or to its start where it is longer than the view.
    fn reveal(&mut self, rect: Rect) -> bool {
        let offset = self.offset();
        let fit = |start: f32, length: f32, view: f32, current: f32| {
            let start = start - REVEAL_MARGIN;
            let length = length + 2.0 * REVEAL_MARGIN;

            if start < current || length > view {
                start
            } else if start + length > current + view {
                start + length - view
            } else {
                current
            }
        };
        let mut target = self.target;

        if self.scrolls(Axis::Vertical) {
            target.y = fit(
                rect.y - self.viewport.y + offset.y,
                rect.height,
                self.viewport.height,
                self.target.y,
            );
        }

        if self.scrolls(Axis::Horizontal) {
            target.x = fit(
                rect.x - self.viewport.x + offset.x,
                rect.width,
                self.viewport.width,
                self.target.x,
            );
        }

        let animation = Animation::ease_out(0.25);
        let moved = self.scroll_to(target, Some(&animation));

        if moved {
            self.show_indicators();
            self.fade_indicators();
        }

        moved
    }
}

type Shared = Rc<RefCell<ScrollState>>;

/// Drains queued phase and scroll-change callbacks outside any `ScrollState` or `Tree` borrow.
fn flush_notifications(shared: &Shared) {
    let (phase_cb, metrics_cb, phases, metrics) = {
        let mut state = shared.borrow_mut();

        if state.pending_phase_changes.is_empty() && state.pending_metrics.is_none() {
            return;
        }

        (
            state.on_phase_change.clone(),
            state.on_scroll_change.clone(),
            std::mem::take(&mut state.pending_phase_changes),
            state.pending_metrics.take(),
        )
    };

    if let Some(callback) = phase_cb {
        for pair in phases {
            callback(pair);
        }
    }

    if let (Some(callback), Some(metrics)) = (metrics_cb, metrics) {
        callback(&metrics);
    }
}

/// Snaps `projected` along a fixed `step` interval within `0.0..=max`. When `step_dir` is `+1` or
/// `-1` (discrete wheel notch), guarantees forward/backward progress past `current` if possible.
fn snap_interval(projected: f32, current: f32, step: f32, max: f32, step_dir: i8) -> f32 {
    if !step.is_finite() || step <= 0.5 || !max.is_finite() || max <= 0.0 {
        return projected.clamp(0.0, max.max(0.0));
    }

    let clamped = projected.clamp(0.0, max);
    let low = (clamped / step).floor() * step;
    let high = ((clamped / step).ceil() * step).min(max);
    let mut best = if (clamped - low).abs() <= (high - clamped).abs() {
        low
    } else {
        high
    };

    if step_dir > 0 && best <= current + 0.5 {
        let next = (((current + 0.5) / step).floor() + 1.0) * step;

        best = next.min(max);
    } else if step_dir < 0 && best >= current - 0.5 {
        let prev = (((current - 0.5) / step).ceil() - 1.0).max(0.0) * step;

        best = prev.max(0.0);
    }

    best.clamp(0.0, max)
}

/// Snaps `projected` to the nearest offset in `targets` (or advances/retreats relative to `current`
/// when `step_dir` is `+1` or `-1`).
fn snap_to_list(targets: &[f32], projected: f32, current: f32, max: f32, step_dir: i8) -> f32 {
    if targets.is_empty() {
        return projected.clamp(0.0, max);
    }

    let clamped = projected.clamp(0.0, max);
    let mut best = targets[0].clamp(0.0, max);
    let mut best_dist = (best - clamped).abs();

    for &candidate in &targets[1..] {
        let candidate = candidate.clamp(0.0, max);
        let dist = (candidate - clamped).abs();

        if dist < best_dist {
            best_dist = dist;
            best = candidate;
        }
    }

    if step_dir > 0 && best <= current + 0.5 {
        if let Some(next) = targets
            .iter()
            .map(|&value| value.clamp(0.0, max))
            .filter(|&value| value > current + 0.5)
            .min_by(f32::total_cmp)
        {
            best = next;
        }
    } else if step_dir < 0
        && best >= current - 0.5
        && let Some(prev) = targets
            .iter()
            .map(|&value| value.clamp(0.0, max))
            .filter(|&value| value < current - 0.5)
            .max_by(f32::total_cmp)
    {
        best = prev;
    }

    best.clamp(0.0, max)
}

/// Collects explicit `.scroll_target()` elements inside `id`, stopping at nested scroll views.
fn collect_explicit_targets(
    layout: &Layout<'_>,
    id: ElementId,
    axis: Axis,
    origin: f32,
    out: &mut Vec<f32>,
) {
    let Some((is_target, scrolls, hidden)) = layout.with_kind(id, |kind| {
        (
            kind.is_scroll_target(),
            kind.scrolls_content(),
            kind.is_hidden(),
        )
    }) else {
        return;
    };

    if hidden {
        return;
    }

    if is_target {
        let frame = layout.frame_of(id);
        let pos = if axis == Axis::Vertical {
            frame.y - origin
        } else {
            frame.x - origin
        };

        out.push(pos);

        return;
    }

    if scrolls {
        return;
    }

    for child in layout.children_seen(id, false) {
        collect_explicit_targets(layout, child, axis, origin, out);
    }
}

/// Parameters for snapping a single scroll axis to view-aligned boundaries.
struct AxisSnapQuery {
    axis: Axis,
    origin: f32,
    projected: f32,
    current: f32,
    max: f32,
    step_dir: i8,
}

/// Resolves the `ViewAligned` snap offset along `query.axis` by inspecting explicit
/// `.scroll_target()` descendants, a virtualized `LazyVStack`/`LazyHStack`, or direct layout
/// children of the content container.
fn view_aligned_snap(tree: &TreeRef, scroll_id: ElementId, query: AxisSnapQuery) -> f32 {
    let mut borrowed = tree.borrow_mut();
    let layout = Layout::new(&mut borrowed);
    let Some(content) = layout.children(scroll_id).first().copied() else {
        return query.projected.clamp(0.0, query.max);
    };

    let mut explicit = Vec::new();
    collect_explicit_targets(&layout, content, query.axis, query.origin, &mut explicit);

    if !explicit.is_empty() {
        explicit.sort_by(f32::total_cmp);

        return snap_to_list(
            &explicit,
            query.projected,
            query.current,
            query.max,
            query.step_dir,
        );
    }

    // Walk through single-child wrappers until we reach a lazy list or a multi-child container.
    let mut node = content;

    loop {
        let node_frame = layout.frame_of(node);
        let node_origin = if query.axis == Axis::Vertical {
            node_frame.y
        } else {
            node_frame.x
        };
        let local_shift = node_origin - query.origin;

        if let Some(Some(local_snap)) = layout.with_kind(node, |kind| {
            kind.snap_nearest(
                query.axis,
                query.projected - local_shift,
                query.current - local_shift,
                query.step_dir,
            )
        }) {
            return (local_snap + local_shift).clamp(0.0, query.max);
        }

        let children = layout.children_seen(node, false);

        if children.len() > 1 {
            let mut targets: Vec<f32> = children
                .into_iter()
                .map(|child| {
                    let frame = layout.frame_of(child);

                    if query.axis == Axis::Vertical {
                        frame.y - query.origin
                    } else {
                        frame.x - query.origin
                    }
                })
                .collect();

            targets.sort_by(f32::total_cmp);

            return snap_to_list(
                &targets,
                query.projected,
                query.current,
                query.max,
                query.step_dir,
            );
        }

        let Some(&only) = children.first() else {
            return query.projected.clamp(0.0, query.max);
        };

        if layout
            .with_kind(only, |kind| kind.scrolls_content())
            .unwrap_or(false)
        {
            return query.projected.clamp(0.0, query.max);
        }

        node = only;
    }
}

/// Computes the snapped target offset outside any `ScrollState` borrow so custom callbacks and
/// `ViewAligned` tree queries never conflict with `RefCell<ScrollState>`.
fn resolve_snap_for(
    shared: &Shared,
    current: Point,
    projected: Point,
    velocity: Point,
    step_dir: (i8, i8),
) -> Point {
    let (axes, behavior, viewport, content_size, max, tree, id) = {
        let state = shared.borrow();

        (
            state.axes,
            state.snap_behavior.clone(),
            state.viewport,
            state.content_size,
            state.max_offset(),
            state.tree.as_ref().and_then(WeakTreeRef::upgrade),
            state.id,
        )
    };

    let clamp_point = |point: Point| {
        let clamp = |value: f32, limit: f32, enabled: bool| {
            if !enabled || !value.is_finite() {
                0.0
            } else {
                value.clamp(0.0, limit)
            }
        };

        Point::new(
            clamp(point.x, max.x, axes.scrolls(Axis::Horizontal)),
            clamp(point.y, max.y, axes.scrolls(Axis::Vertical)),
        )
    };

    match behavior {
        ScrollSnapBehavior::None => clamp_point(projected),
        ScrollSnapBehavior::Paging => Point::new(
            if axes.scrolls(Axis::Horizontal) && max.x > 0.5 {
                snap_interval(projected.x, current.x, viewport.width, max.x, step_dir.0)
            } else {
                0.0
            },
            if axes.scrolls(Axis::Vertical) && max.y > 0.5 {
                snap_interval(projected.y, current.y, viewport.height, max.y, step_dir.1)
            } else {
                0.0
            },
        ),
        ScrollSnapBehavior::Step(step) => Point::new(
            if axes.scrolls(Axis::Horizontal) && max.x > 0.5 {
                snap_interval(projected.x, current.x, step, max.x, step_dir.0)
            } else {
                0.0
            },
            if axes.scrolls(Axis::Vertical) && max.y > 0.5 {
                snap_interval(projected.y, current.y, step, max.y, step_dir.1)
            } else {
                0.0
            },
        ),
        ScrollSnapBehavior::ViewAligned => {
            let (Some(tree), Some(id)) = (tree, id) else {
                return clamp_point(projected);
            };

            Point::new(
                if axes.scrolls(Axis::Horizontal) && max.x > 0.5 {
                    view_aligned_snap(
                        &tree,
                        id,
                        AxisSnapQuery {
                            axis: Axis::Horizontal,
                            origin: viewport.x,
                            projected: projected.x,
                            current: current.x,
                            max: max.x,
                            step_dir: step_dir.0,
                        },
                    )
                } else {
                    0.0
                },
                if axes.scrolls(Axis::Vertical) && max.y > 0.5 {
                    view_aligned_snap(
                        &tree,
                        id,
                        AxisSnapQuery {
                            axis: Axis::Vertical,
                            origin: viewport.y,
                            projected: projected.y,
                            current: current.y,
                            max: max.y,
                            step_dir: step_dir.1,
                        },
                    )
                } else {
                    0.0
                },
            )
        }
        ScrollSnapBehavior::Custom(choose) => {
            let request = ScrollSnapRequest {
                current_offset: current,
                projected_offset: clamp_point(projected),
                velocity,
                viewport_size: viewport.size(),
                content_size,
            };

            clamp_point(choose(request))
        }
    }
}

impl ViewNode for ScrollView {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let state: Shared = Rc::new(RefCell::new(ScrollState {
            axes: self.axes,
            shows_indicators: true,
            sticks_to_end: false,
            snap_behavior: self.snap_behavior.clone(),
            viewport: Rect::default(),
            drawn_viewport: Rect::default(),
            content_size: Size::default(),
            target: Point::default(),
            offset_x: Animated::new(0.0),
            offset_y: Animated::new(0.0),
            indicators: Animated::new(0.0),
            pinned: true,
            hovered: false,
            dragging: None,
            drag_start: Point::default(),
            drag_offset: Point::default(),
            touch_scrolling: false,
            touch_last: Point::default(),
            raw_touch_offset: Point::default(),
            overscroll: None,
            velocity: VelocityTracker::new(),
            trackpad_scrolling: false,
            trackpad_velocity: VelocityTracker::new(),
            motion_x: ScrollMotion::new(),
            motion_y: ScrollMotion::new(),
            phase: ScrollPhase::Idle,
            last_metrics: ScrollMetrics::default(),
            last_sample_time: None,
            last_sample_offset: Point::default(),
            on_phase_change: self.on_phase_change.clone(),
            on_scroll_change: self.on_scroll_change.clone(),
            pending_phase_changes: Vec::new(),
            pending_metrics: None,
            parent_scroll: elg_reactive::untrack(|| {
                context
                    .environment()
                    .get::<ScrollInfoKey>()
                    .as_ref()
                    .map(Rc::downgrade)
            }),
            id: None,
            tree: Some(context.tree().downgrade()),
            position: self.position.clone(),
            environment: context.environment().clone(),
            lists: Vec::new(),
        }));

        if let Some(position) = &self.position {
            position.target.borrow_mut().state = Some(Rc::downgrade(&state));
        }

        let handler: HandlerRef = Rc::new(RefCell::new(ScrollHandler {
            state: state.clone(),
            touch: ScrollTouchRecognizer::new(state.clone()),
        }));
        let id = context.tree().insert(ScrollElement {
            state: state.clone(),
            binding: EventBinding {
                handler,
                enabled: true,
                filtered: true,
                environment: context.environment().clone(),
            },
        });

        state.borrow_mut().id = Some(id);

        // Flush any scroll phase or metrics callbacks queued during paint outside the tree borrow.
        let weak_state = Rc::downgrade(&state);

        context.tree().register_after_paint(
            id,
            Rc::new(move || {
                if let Some(shared) = weak_state.upgrade() {
                    flush_notifications(&shared);
                }
            }),
        );

        context.bind_as(
            id,
            "shows_indicators",
            self.shows_indicators.clone(),
            |element: &mut ScrollElement, shows| {
                element.state.borrow_mut().shows_indicators = shows;

                Change::Paint
            },
        );

        context.bind_as(
            id,
            "sticks_to_end",
            self.sticks_to_end.clone(),
            |element: &mut ScrollElement, sticks| {
                let mut state = element.state.borrow_mut();

                if state.sticks_to_end == sticks {
                    return Change::None;
                }

                state.sticks_to_end = sticks;

                Change::Layout
            },
        );

        crate::view::update::watch_owned_children(context, id);

        // The lists inside that make their items as they scroll into sight ask this view what shows.
        let mut inside = context.environment().clone();
        let info: Rc<dyn ScrollInfo> = state;

        inside.set::<ScrollInfoKey>(Some(info));

        let content = self
            .content
            .lower_owned(&context.with_environment(inside).with_spacer_axis(None));

        context.tree().attach(id, content);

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
            .and_then(|old| old.downcast_ref::<ScrollView>())
        else {
            return false;
        };

        let Some(state) = context
            .tree()
            .with_kind_mut(id, |element: &mut ScrollElement| {
                element.binding.environment = context.environment().clone();
                element.state.clone()
            })
        else {
            return false;
        };

        let mut invalidate_layout = false;
        let mut notify_lists = Vec::new();
        let parent_scroll = elg_reactive::untrack(|| {
            context
                .environment()
                .get::<ScrollInfoKey>()
                .as_ref()
                .map(Rc::downgrade)
        });

        {
            let mut s = state.borrow_mut();
            s.environment = context.environment().clone();
            s.parent_scroll = parent_scroll;
            s.snap_behavior = self.snap_behavior.clone();
            s.on_phase_change = self.on_phase_change.clone();
            s.on_scroll_change = self.on_scroll_change.clone();

            if s.axes != self.axes {
                s.axes = self.axes;
                if !matches!(self.axes, ScrollAxes::Horizontal | ScrollAxes::Both) {
                    s.target.x = 0.0;
                    s.offset_x.set(0.0, None);
                    s.motion_x.stop();
                }
                if !matches!(self.axes, ScrollAxes::Vertical | ScrollAxes::Both) {
                    s.target.y = 0.0;
                    s.offset_y.set(0.0, None);
                    s.motion_y.stop();
                }
                s.overscroll = None;
                invalidate_layout = true;
                notify_lists = s.lists.clone();
            }

            let same_position = match (&s.position, &self.position) {
                (Some(a), Some(b)) => Rc::ptr_eq(&a.target, &b.target),
                (None, None) => true,
                _ => false,
            };

            if !same_position {
                if let Some(old_pos) = s.position.take() {
                    let mut target = old_pos.target.borrow_mut();

                    if target
                        .state
                        .as_ref()
                        .is_some_and(|weak| Weak::ptr_eq(weak, &Rc::downgrade(&state)))
                    {
                        target.state = None;
                    }
                }

                s.position = self.position.clone();

                if let Some(new_pos) = &self.position {
                    let mut target = new_pos.target.borrow_mut();
                    target.state = Some(Rc::downgrade(&state));

                    if target.request.is_some() {
                        invalidate_layout = true;
                    }
                }

                s.sync_observation(frame_time());
            }
        }

        if invalidate_layout {
            context.tree().invalidate_layout(id);
            for list in notify_lists {
                context.tree().invalidate_layout(list);
            }
        }

        let mut ok = context.rebind::<ScrollElement, bool>(
            id,
            "shows_indicators",
            self.shows_indicators.clone(),
        );
        ok &=
            context.rebind::<ScrollElement, bool>(id, "sticks_to_end", self.sticks_to_end.clone());

        if !ok {
            return false;
        }

        let mut inside = context.environment().clone();
        let info: Rc<dyn ScrollInfo> = state;

        inside.set::<ScrollInfoKey>(Some(info));

        crate::view::update::update_only_child(
            &self.content,
            &old.content,
            id,
            &context.with_environment(inside).with_spacer_axis(None),
        )
    }
}

/// The list inside `from` that has the item `key`, and where the item is along it.
fn find_item(
    layout: &mut Layout<'_>,
    from: ElementId,
    key: &ItemKey,
) -> Option<(ElementId, Axis, f32)> {
    if let Some((axis, offset)) = layout.item_offset(from, key) {
        return Some((from, axis, offset));
    }

    layout
        .children(from)
        .into_iter()
        .find_map(|child| find_item(layout, child, key))
}

struct ScrollElement {
    state: Shared,
    binding: EventBinding,
}

impl ScrollElement {
    fn content(layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }
}

impl ElementKind for ScrollElement {
    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        info.role = crate::accessibility::AccessRole::ScrollView;
    }

    fn name(&self) -> &'static str {
        "ScrollView"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let state = self.state.borrow();
        let offset = state.offset();

        out.badges.scroll = true;
        out.badges.clip = true;
        out.property("offset", format!("{:.0}, {:.0}", offset.x, offset.y));
        out.property(
            "viewport",
            format!("{:.0} × {:.0}", state.viewport.width, state.viewport.height),
        );
        out.property(
            "content",
            format!(
                "{:.0} × {:.0}",
                state.content_size.width, state.content_size.height
            ),
        );
    }

    fn event_binding(&self) -> Option<EventBinding> {
        Some(self.binding.clone())
    }

    /// The content is laid out in place, and drawn and hit moved by the offset.
    fn content_offset(&self) -> Point {
        let offset = self.state.borrow().offset();

        Point::new(-offset.x, -offset.y)
    }

    fn scrolls_content(&self) -> bool {
        true
    }

    fn clips_hit_testing(&self) -> bool {
        true
    }

    fn clips_drawing(&self) -> bool {
        true
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let Some(content) = Self::content(layout, id) else {
            return Size::default();
        };
        let ideal = layout.size_that_fits(content, self.content_proposal(proposal));

        // It takes all it is offered; where nothing is, it is as big as its content.
        Size::new(
            proposal
                .width
                .filter(|w| w.is_finite())
                .unwrap_or(ideal.width),
            proposal
                .height
                .filter(|h| h.is_finite())
                .unwrap_or(ideal.height),
        )
    }

    fn arrange(&mut self, layout: &mut Layout<'_>, id: ElementId, bounds: Rect, _: ProposedSize) {
        let Some(content) = Self::content(layout, id) else {
            return;
        };
        let (resized, before_target, resize_lists) = {
            let mut state = self.state.borrow_mut();
            let resized =
                state.viewport.width != bounds.width || state.viewport.height != bounds.height;
            let before_target = state.target;

            state.viewport = bounds;
            state.drawn_viewport = bounds;

            let lists = if resized {
                state.lists.clone()
            } else {
                Vec::new()
            };

            (resized, before_target, lists)
        };

        // Invalidate lazy lists (and any wrapper around them) before measuring `content` on a
        // viewport resize so wrappers that depend on the viewport size re-measure cleanly.
        for list in resize_lists {
            layout.invalidate_layout(list);
        }

        let inner = self.content_proposal(ProposedSize {
            width: Some(bounds.width),
            height: Some(bounds.height),
        });
        let size = layout.size_that_fits(content, inner);

        {
            let mut state = self.state.borrow_mut();

            state.content_size = size;
            state.step_motion(frame_time());

            let max = state.max_offset();

            // Staying in range when the content or the view changed size.
            if state.target.x > max.x || state.target.y > max.y {
                let target = Point::new(state.target.x.min(max.x), state.target.y.min(max.y));

                state.target = target;
                state.offset_x.set(target.x, None);
                state.offset_y.set(target.y, None);
            }

            if let Some(mut overscroll) = state.overscroll {
                if max.x <= 0.5 {
                    overscroll.x = 0.0;
                    state.raw_touch_offset.x = 0.0;
                }

                if max.y <= 0.5 {
                    overscroll.y = 0.0;
                    state.raw_touch_offset.y = 0.0;
                }

                state.overscroll = Some(overscroll);
            }

            // Following the end, which moved: go with it (unless actively dragging by touch).
            if !state.touch_scrolling
                && state.sticks_to_end
                && state.pinned
                && state.scrolls(Axis::Vertical)
                && state.target.y != max.y
            {
                state.target.y = max.y;
                state.offset_y.set(max.y, None);
            }

            state.apply_request();
        }

        self.aim_at_item(layout, content, bounds);
        self.state.borrow_mut().sync_observation(frame_time());

        // The lists inside decide which rows to make by what shows: invalidate them before placing
        // `content` whenever the programmatic scroll target changed, because `Layout::place` would
        // otherwise skip unchanged `content` bounds/proposal.
        let lists = {
            let state = self.state.borrow();

            if !resized && state.target != before_target {
                state.lists.clone()
            } else {
                Vec::new()
            }
        };

        for list in lists {
            layout.invalidate_layout(list);
        }

        // Along the axes that scroll the content starts at the corner; across them it is centred.
        let state = self.state.borrow();
        let x = if state.scrolls(Axis::Horizontal) {
            bounds.x
        } else {
            bounds.x + (bounds.width - size.width) / 2.0
        };
        let y = if state.scrolls(Axis::Vertical) {
            bounds.y
        } else {
            bounds.y + (bounds.height - size.height) / 2.0
        };

        drop(state);

        layout.place(content, Point::new(x, y), inner);
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let Some(content) = Self::content(layout, id) else {
            return;
        };

        // Advance momentum/bounce before painting so visual offset and lazy lists stay in sync.
        let viewport = layout.frame_of(id);
        let now = frame_time();
        let (moved, lists) = {
            let mut state = self.state.borrow_mut();

            state.drawn_viewport = viewport;

            let moved = state.step_motion(now);

            state.sync_observation(now);

            let active = state.motion_x.is_active() || state.motion_y.is_active();
            let lists = if moved || active {
                state.lists.clone()
            } else {
                Vec::new()
            };

            (moved, lists)
        };
        let had_lists = !lists.is_empty();

        for list_id in lists {
            layout.invalidate_layout(list_id);
        }

        let mut inner = list.scratch();

        layout.paint(content, &mut inner);
        list.absorb(&inner);

        let state = self.state.borrow();
        let offset = state.offset();
        let scale = if list.scale > 0.0 { list.scale } else { 1.0 };
        let whole = |value: f32| (value * scale).round() / scale;
        let offset = Point::new(whole(offset.x), whole(offset.y));

        list.hold_rings_of(&mut inner, viewport, Point::new(-offset.x, -offset.y));

        // The content is where it was laid out, and the renderer moves it by the offset, on whole
        // pixels of the window.
        list.commands.push(Command::Scroll(Scroll {
            id: id.number() + 1,
            viewport,
            offset,
            children: inner.commands,
        }));

        if state.asks_for_frames() || (moved && had_lists) {
            list.animating = true;
        }

        let visibility = state.indicators.current().clamp(0.0, 1.0);

        if visibility <= 0.0 {
            return;
        }

        let mut color = state.environment.color(ThemeColor::Secondary);

        color.a *= INDICATOR_ALPHA * visibility;

        for axis in [Axis::Vertical, Axis::Horizontal] {
            if let Some(thumb) = state.thumb(axis, viewport) {
                list.commands.push(Command::Rect(RectCommand {
                    rect: thumb.rect,
                    radii: CornerRadii::all(BAR_THICKNESS / 2.0),
                    fill: ShapeStyle::Color(color),
                    border: Color::CLEAR,
                    border_width: 0.0,
                }));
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
        let frame = layout.frame_of(id);

        if !contains(frame, point) {
            // Clipped.
            return false;
        }

        let (on_bar, offset) = {
            let mut state = self.state.borrow_mut();

            state.drawn_viewport = frame;

            (state.thumb_at(point, frame).is_some(), state.offset())
        };

        if !on_bar && let Some(content) = Self::content(layout, id) {
            // The content is drawn moved by the offset, and so is hit there.
            layout.hit_test(
                content,
                Point::new(point.x + offset.x, point.y + offset.y),
                path,
            );
        }

        // The empty space inside still scrolls.
        true
    }

    fn reveal(&mut self, rect: Rect) -> bool {
        self.state.borrow_mut().reveal(rect)
    }

    fn lists(&self) -> Vec<ElementId> {
        self.state.borrow().lists.clone()
    }
}

impl ScrollElement {
    /// Scrolls to the item of a lazy list inside that a scroll position was asked for, and asks again
    /// for a few layouts, as the sizes of the items above it become real and it moves.
    fn aim_at_item(&self, layout: &mut Layout<'_>, content: ElementId, bounds: Rect) {
        let asked = {
            let state = self.state.borrow();

            state
                .position
                .as_ref()
                .and_then(|position| match &position.target.borrow().request {
                    Some(Request::Item { key, settle }) => Some((key.clone(), *settle)),
                    _ => None,
                })
        };

        let Some((key, settle)) = asked else {
            return;
        };

        let found = find_item(layout, content, &key);
        let mut state = self.state.borrow_mut();

        if let Some((stack, axis, offset)) = found {
            let frame = layout.target_of(stack);
            let mut target = state.target;

            // Along the axis that the list lays out along.
            if axis == Axis::Vertical {
                target.y = frame.y - bounds.y + offset;
            } else {
                target.x = frame.x - bounds.x + offset;
            }

            state.scroll_to(target, None);
            state.show_indicators();
            state.fade_indicators();
        }

        if let Some(position) = &state.position {
            let mut target = position.target.borrow_mut();

            if found.is_none() || settle <= 1 {
                target.request = None;
            } else {
                target.request = Some(Request::Item {
                    key,
                    settle: settle - 1,
                });
            }
        }
    }

    /// The content has its ideal size along the axes that scroll, and the size offered across them.
    fn content_proposal(&self, proposal: ProposedSize) -> ProposedSize {
        let state = self.state.borrow();

        ProposedSize {
            width: if state.scrolls(Axis::Horizontal) {
                None
            } else {
                proposal.width
            },
            height: if state.scrolls(Axis::Vertical) {
                None
            } else {
                proposal.height
            },
        }
    }
}

struct ScrollHandler {
    state: Shared,
    touch: ScrollTouchRecognizer,
}

/// Touch-only gesture recognizer that claims finger drags on a `ScrollView` after crossing
/// [`TOUCH_SCROLL_SLOP`] along a scrollable axis (or immediately on touchdown to catch fast
/// coasting momentum).
struct ScrollTouchRecognizer {
    state: Shared,
    tracking: bool,
    start: Point,
    start_offset: Point,
}

impl ScrollTouchRecognizer {
    fn new(state: Shared) -> Self {
        Self {
            state,
            tracking: false,
            start: Point::default(),
            start_offset: Point::default(),
        }
    }

    /// Whether an ancestor `ScrollView` can scroll along `axis`.
    fn has_scrollable_parent(state: &ScrollState, axis: Axis) -> bool {
        state
            .parent_scroll
            .as_ref()
            .and_then(Weak::upgrade)
            .is_some_and(|parent| parent.can_scroll_axis(axis))
    }

    /// Checks whether this `ScrollView` should claim a finger drag with window delta `(dx, dy)`.
    fn can_claim(state: &ScrollState, dx: f32, dy: f32) -> bool {
        let max = state.max_offset();
        let offset = state.offset();
        // Dragging finger up (dy < 0) scrolls down (scroll_dy > 0).
        let scroll_dx = -dx;
        let scroll_dy = -dy;
        let at_edge = |pos: f32, max: f32, delta: f32| {
            (delta < 0.0 && pos <= 0.5) || (delta > 0.0 && pos >= max - 0.5)
        };

        match state.axes {
            ScrollAxes::Vertical => {
                if dy.abs() < dx.abs() || max.y <= 0.5 {
                    return false;
                }

                // Hand off to an enclosing vertical scroll view when already at our edge.
                if at_edge(offset.y, max.y, scroll_dy)
                    && Self::has_scrollable_parent(state, Axis::Vertical)
                {
                    return false;
                }

                true
            }
            ScrollAxes::Horizontal => {
                if dx.abs() < dy.abs() || max.x <= 0.5 {
                    return false;
                }

                if at_edge(offset.x, max.x, scroll_dx)
                    && Self::has_scrollable_parent(state, Axis::Horizontal)
                {
                    return false;
                }

                true
            }
            ScrollAxes::Both => {
                let can_x = max.x > 0.5
                    && dx.abs() > 0.0
                    && !(at_edge(offset.x, max.x, scroll_dx)
                        && Self::has_scrollable_parent(state, Axis::Horizontal));
                let can_y = max.y > 0.5
                    && dy.abs() > 0.0
                    && !(at_edge(offset.y, max.y, scroll_dy)
                        && Self::has_scrollable_parent(state, Axis::Vertical));

                can_x || can_y
            }
        }
    }

    fn begin_scroll(state: &mut ScrollState, start_offset: Point, at: Point) {
        state.touch_scrolling = true;
        state.touch_last = at;
        state.raw_touch_offset = start_offset;
        state.velocity.clear();
        state.show_indicators();
        state.sync_observation(frame_time());
    }
}

impl GestureRecognizer for ScrollTouchRecognizer {
    fn options(&self) -> GestureOptions {
        GestureOptions {
            priority: GesturePriority::Normal,
            simultaneous: false,
        }
    }

    fn observe(&mut self, event: &PointerEvent, _frame: Rect) -> bool {
        if event.source != PointerSource::Touch {
            return false;
        }

        match event.kind {
            PointerKind::Down if event.button == PointerButton::Left => {
                let mut state = self.state.borrow_mut();

                state.step_motion(frame_time());

                let speed = state.motion_x.velocity().hypot(state.motion_y.velocity());
                let max = state.max_offset();
                let visual = state.offset();
                let is_overscrolled = visual.x < -0.5
                    || visual.x > max.x + 0.5
                    || visual.y < -0.5
                    || visual.y > max.y + 0.5;
                let was_active = state.motion_x.is_active() || state.motion_y.is_active();
                let was_fast = was_active && (speed > CATCH_SPEED || is_overscrolled);

                // Touching down stops active coasting immediately.
                state.motion_x.stop();
                state.motion_y.stop();

                let raw = Point::new(
                    unrubber_band(visual.x, 0.0, max.x, state.viewport.width),
                    unrubber_band(visual.y, 0.0, max.y, state.viewport.height),
                );

                self.start = event.window_location;
                self.start_offset = raw;

                if was_fast {
                    // Claim immediately so catching a fast scroll does not click an item underneath.
                    state.overscroll = Some(visual);
                    Self::begin_scroll(&mut state, raw, event.window_location);
                    drop(state);
                    flush_notifications(&self.state);
                    self.tracking = false;

                    return true;
                }

                // If overscrolled at slow speed, keep visual offset until release or drag.
                if !is_overscrolled {
                    state.overscroll = None;
                }

                if was_active {
                    state.fade_indicators();
                    state.sync_observation(frame_time());
                }

                drop(state);

                if was_active {
                    flush_notifications(&self.state);
                }

                self.tracking = true;

                false
            }
            PointerKind::Move if self.tracking => {
                let dx = event.window_location.x - self.start.x;
                let dy = event.window_location.y - self.start.y;

                if dx.hypot(dy) < TOUCH_SCROLL_SLOP {
                    return false;
                }

                let mut state = self.state.borrow_mut();

                if !Self::can_claim(&state, dx, dy) {
                    // Perpendicular drag or nested edge: reject so another control/scroll view can win.
                    drop(state);
                    self.tracking = false;

                    return false;
                }

                Self::begin_scroll(&mut state, self.start_offset, event.window_location);
                drop(state);
                flush_notifications(&self.state);
                self.tracking = false;

                true
            }
            PointerKind::Up | PointerKind::Cancel => {
                self.tracking = false;

                false
            }
            _ => false,
        }
    }

    fn reset(&mut self) {
        self.tracking = false;
    }
}

impl ScrollHandler {
    /// Repaints the scroll view without invalidating lazy lists inside it (for indicator fades).
    fn repaint(&self) {
        let (tree, id) = {
            let state = self.state.borrow();

            (state.tree.as_ref().and_then(WeakTreeRef::upgrade), state.id)
        };

        if let (Some(tree), Some(id)) = (tree, id) {
            tree.invalidate_paint(id);
        }
    }

    /// Another frame is wanted, as what is shown moved.
    fn moved(&self) {
        let (tree, id) = {
            let state = self.state.borrow();

            (state.tree.as_ref().and_then(WeakTreeRef::upgrade), state.id)
        };

        if let (Some(tree), Some(id)) = (tree, id) {
            tree.invalidate_paint(id);

            // What shows changed, and the lists inside make their rows by it.
            let lists = {
                let mut state = self.state.borrow_mut();
                state.lists.retain(|list| tree.contains(*list));
                state.lists.clone()
            };

            for list in lists {
                tree.invalidate_layout(list);
            }
        }
    }

    fn wheel(&self, event: &ScrollEvent) -> EventResult {
        let mut dx = event.dx;
        let mut dy = event.dy;
        let now = if event.time > 0.0 {
            event.time
        } else {
            frame_time()
        };

        // Phased trackpad scroll gestures track fingers directly while dragging and settle onto
        // any configured snap target when the gesture ends.
        if event.phase != GesturePhase::None {
            return self.trackpad_scroll(event, now);
        }

        let (dx, dy, has_snap, current, max) = {
            let state = self.state.borrow();

            // The notches of a wheel scroll a view that scrolls only sideways, which it only gets
            // when a gesture starts over it. A touch pad scrolls sideways by itself.
            if state.axes == ScrollAxes::Horizontal && dx == 0.0 && !event.precise {
                std::mem::swap(&mut dx, &mut dy);
            }

            let dx = if state.scrolls(Axis::Horizontal) {
                dx
            } else {
                0.0
            };
            let dy = if state.scrolls(Axis::Vertical) {
                dy
            } else {
                0.0
            };

            (
                dx,
                dy,
                state.snap_behavior.is_active(),
                state.target,
                state.max_offset(),
            )
        };

        if dx == 0.0 && dy == 0.0 {
            return EventResult::NONE;
        }

        let target = if has_snap {
            let projected = Point::new(
                (current.x + dx).clamp(0.0, max.x),
                (current.y + dy).clamp(0.0, max.y),
            );
            let dir = |delta: f32| {
                if event.precise || delta == 0.0 {
                    0
                } else if delta > 0.0 {
                    1
                } else {
                    -1
                }
            };

            resolve_snap_for(
                &self.state,
                current,
                projected,
                Point::default(),
                (dir(dx), dir(dy)),
            )
        } else {
            Point::new(current.x + dx, current.y + dy)
        };

        let mut state = self.state.borrow_mut();
        let animation = if has_snap {
            Animation::ease_out(0.25)
        } else {
            Animation::ease_out(0.16)
        };
        let animate = has_snap || !event.precise;
        let moved = state.scroll_to(target, animate.then_some(&animation));

        // At the end, an outer scroll view may take it.
        if !moved {
            return EventResult::NONE;
        }

        state.show_indicators();
        state.fade_indicators();
        state.sync_observation(frame_time());

        EventResult {
            consumed: true,
            redraw: true,
            cancellable: false,
        }
    }

    fn trackpad_scroll(&self, event: &ScrollEvent, now: f64) -> EventResult {
        let (dx, dy) = {
            let state = self.state.borrow();

            (
                if state.scrolls(Axis::Horizontal) {
                    event.dx
                } else {
                    0.0
                },
                if state.scrolls(Axis::Vertical) {
                    event.dy
                } else {
                    0.0
                },
            )
        };

        match event.phase {
            GesturePhase::Began | GesturePhase::Changed => {
                if dx == 0.0 && dy == 0.0 {
                    return EventResult::NONE;
                }

                let mut state = self.state.borrow_mut();

                if event.phase == GesturePhase::Began || !state.trackpad_scrolling {
                    state.trackpad_velocity.clear();
                }

                let target = Point::new(state.target.x + dx, state.target.y + dy);
                let moved = state.scroll_to(target, None);

                if !moved {
                    return EventResult::NONE;
                }

                state.trackpad_scrolling = true;
                state.trackpad_velocity.push(now, dx, dy);
                state.show_indicators();
                state.sync_observation(frame_time());

                EventResult {
                    consumed: true,
                    redraw: true,
                    cancellable: false,
                }
            }
            GesturePhase::Ended | GesturePhase::Cancelled => {
                let cancelled = event.phase == GesturePhase::Cancelled;
                let (was_trackpad, moved, has_snap, visual, vx, vy, max, scrolls_x, scrolls_y) = {
                    let mut state = self.state.borrow_mut();
                    let was_trackpad = state.trackpad_scrolling;
                    let mut moved = false;

                    if dx != 0.0 || dy != 0.0 {
                        let target = Point::new(state.target.x + dx, state.target.y + dy);

                        moved = state.scroll_to(target, None);

                        if moved {
                            state.trackpad_velocity.push(now, dx, dy);
                        }
                    }

                    let (vx, vy) = if cancelled {
                        (0.0, 0.0)
                    } else {
                        state.trackpad_velocity.velocity(now)
                    };

                    state.trackpad_scrolling = false;
                    state.trackpad_velocity.clear();

                    (
                        was_trackpad,
                        moved,
                        state.snap_behavior.is_active(),
                        state.offset(),
                        vx,
                        vy,
                        state.max_offset(),
                        state.scrolls(Axis::Horizontal),
                        state.scrolls(Axis::Vertical),
                    )
                };

                if !was_trackpad && !moved {
                    return EventResult::NONE;
                }

                if has_snap {
                    let projected = Point::new(
                        if scrolls_x && max.x > 0.5 {
                            ScrollMotion::projected_position(visual.x, vx, max.x)
                        } else {
                            0.0
                        },
                        if scrolls_y && max.y > 0.5 {
                            ScrollMotion::projected_position(visual.y, vy, max.y)
                        } else {
                            0.0
                        },
                    );
                    let snapped = resolve_snap_for(
                        &self.state,
                        visual,
                        projected,
                        Point::new(vx, vy),
                        (0, 0),
                    );
                    let clock = frame_time();
                    let mut state = self.state.borrow_mut();

                    if scrolls_x && max.x > 0.5 {
                        state
                            .motion_x
                            .start_to(visual.x, vx, snapped.x, max.x, clock);
                    } else {
                        state.motion_x.stop();
                    }

                    if scrolls_y && max.y > 0.5 {
                        state
                            .motion_y
                            .start_to(visual.y, vy, snapped.y, max.y, clock);
                    } else {
                        state.motion_y.stop();
                    }

                    if !state.motion_x.is_active() && !state.motion_y.is_active() {
                        state.overscroll = None;
                        state.fade_indicators();
                    }

                    state.sync_observation(clock);

                    return EventResult {
                        consumed: true,
                        redraw: true,
                        cancellable: false,
                    };
                }

                let mut state = self.state.borrow_mut();

                state.fade_indicators();
                state.sync_observation(frame_time());

                EventResult {
                    consumed: true,
                    redraw: moved,
                    cancellable: false,
                }
            }
            GesturePhase::None => EventResult::NONE,
        }
    }
}

impl EventHandler for ScrollHandler {
    fn scroll(&mut self, event: &ScrollEvent, _: Rect) -> EventResult {
        // A touch pad's gesture follows its fingers, and the coasting that the system adds is not
        // taken: a view glides on its own.
        if event.momentum {
            return EventResult::NONE;
        }

        let result = self.wheel(event);

        flush_notifications(&self.state);

        if result.redraw {
            self.moved();
        }

        result
    }

    fn hover(&mut self, inside: bool) -> EventResult {
        {
            let mut state = self.state.borrow_mut();

            state.hovered = inside;

            if inside {
                let appear = Animation::ease_out(0.15);

                state.indicators.set(1.0, Some(&appear));
            } else {
                state.fade_indicators();
            }
        }

        self.repaint();

        EventResult::NONE
    }

    fn hover_delay(&self) -> Option<HoverDelay> {
        Some(HoverDelay::default())
    }

    fn recognizer(&mut self) -> Option<&mut dyn GestureRecognizer> {
        Some(&mut self.touch)
    }

    fn pointer(&mut self, event: &PointerEvent, bounds: Rect) -> EventResult {
        let touch_scrolling = self.state.borrow().touch_scrolling;
        let result = if touch_scrolling {
            match event.kind {
                PointerKind::Move => {
                    let mut state = self.state.borrow_mut();
                    let now = frame_time();
                    let max = state.max_offset();
                    let step_x = if state.scrolls(Axis::Horizontal) && max.x > 0.5 {
                        -(event.window_location.x - state.touch_last.x)
                    } else {
                        0.0
                    };
                    let step_y = if state.scrolls(Axis::Vertical) && max.y > 0.5 {
                        -(event.window_location.y - state.touch_last.y)
                    } else {
                        0.0
                    };

                    state.touch_last = event.window_location;
                    state.velocity.push(now, step_x, step_y);
                    state.raw_touch_offset.x += step_x;
                    state.raw_touch_offset.y += step_y;

                    let visual = Point::new(
                        if state.scrolls(Axis::Horizontal) && max.x > 0.5 {
                            rubber_band(state.raw_touch_offset.x, 0.0, max.x, state.viewport.width)
                        } else {
                            0.0
                        },
                        if state.scrolls(Axis::Vertical) && max.y > 0.5 {
                            rubber_band(state.raw_touch_offset.y, 0.0, max.y, state.viewport.height)
                        } else {
                            0.0
                        },
                    );
                    let clamped =
                        Point::new(visual.x.clamp(0.0, max.x), visual.y.clamp(0.0, max.y));

                    state.overscroll = Some(visual);
                    state.target = clamped;
                    state.offset_x.set(clamped.x, None);
                    state.offset_y.set(clamped.y, None);
                    state.pinned = clamped.y >= max.y - 0.5;
                    state.sync_observation(now);

                    EventResult {
                        consumed: true,
                        redraw: true,
                        cancellable: false,
                    }
                }
                PointerKind::Up if event.button != PointerButton::Left => {
                    return EventResult::NONE;
                }
                PointerKind::Up | PointerKind::Cancel => {
                    let cancelled = event.kind == PointerKind::Cancel;
                    let now = frame_time();
                    let (vx, vy, max, visual, has_snap, scrolls_x, scrolls_y) = {
                        let mut state = self.state.borrow_mut();
                        let (vx, vy) = if cancelled {
                            (0.0, 0.0)
                        } else {
                            state.velocity.velocity(now)
                        };
                        let max = state.max_offset();
                        let visual = state.offset();
                        let has_snap = state.snap_behavior.is_active();
                        let scrolls_x = state.scrolls(Axis::Horizontal);
                        let scrolls_y = state.scrolls(Axis::Vertical);

                        state.touch_scrolling = false;
                        state.velocity.clear();

                        (vx, vy, max, visual, has_snap, scrolls_x, scrolls_y)
                    };

                    if has_snap {
                        let projected = Point::new(
                            if scrolls_x && max.x > 0.5 {
                                ScrollMotion::projected_position(visual.x, vx, max.x)
                            } else {
                                0.0
                            },
                            if scrolls_y && max.y > 0.5 {
                                ScrollMotion::projected_position(visual.y, vy, max.y)
                            } else {
                                0.0
                            },
                        );
                        let snapped = resolve_snap_for(
                            &self.state,
                            visual,
                            projected,
                            Point::new(vx, vy),
                            (0, 0),
                        );
                        let mut state = self.state.borrow_mut();

                        if scrolls_x && max.x > 0.5 {
                            state.motion_x.start_to(visual.x, vx, snapped.x, max.x, now);
                        } else {
                            state.motion_x.stop();
                        }

                        if scrolls_y && max.y > 0.5 {
                            state.motion_y.start_to(visual.y, vy, snapped.y, max.y, now);
                        } else {
                            state.motion_y.stop();
                        }

                        if !state.motion_x.is_active() && !state.motion_y.is_active() {
                            state.overscroll = None;
                            state.fade_indicators();
                        }

                        state.sync_observation(now);
                    } else {
                        let mut state = self.state.borrow_mut();

                        if scrolls_x && max.x > 0.5 {
                            state.motion_x.start(visual.x, vx, max.x, now);
                        } else {
                            state.motion_x.stop();
                        }

                        if scrolls_y && max.y > 0.5 {
                            state.motion_y.start(visual.y, vy, max.y, now);
                        } else {
                            state.motion_y.stop();
                        }

                        if !state.motion_x.is_active() && !state.motion_y.is_active() {
                            state.overscroll = None;
                            state.fade_indicators();
                        }

                        state.sync_observation(now);
                    }

                    EventResult {
                        consumed: true,
                        redraw: true,
                        cancellable: false,
                    }
                }
                _ => return EventResult::NONE,
            }
        } else {
            match event.kind {
                PointerKind::Down
                    if event.button == PointerButton::Left
                        && event.source != PointerSource::Touch =>
                {
                    let mut state = self.state.borrow_mut();

                    state.dragging = state.thumb_at(event.location, bounds);

                    if state.dragging.is_none() {
                        return EventResult::NONE;
                    }

                    state.stop_motion();
                    state.drag_start = event.location;
                    state.drag_offset = state.target;
                    state.show_indicators();
                    state.sync_observation(frame_time());

                    EventResult {
                        consumed: true,
                        redraw: true,
                        cancellable: false,
                    }
                }
                PointerKind::Move => {
                    let mut state = self.state.borrow_mut();
                    let Some(axis) = state.dragging else {
                        return EventResult::NONE;
                    };

                    let Some(thumb) = state.thumb(axis, bounds).filter(|thumb| thumb.travel > 0.0)
                    else {
                        return EventResult::consumed();
                    };

                    // The thumb follows the pointer: its travel is the whole range.
                    let max = state.max_offset();
                    let mut target = state.drag_offset;

                    if axis == Axis::Vertical {
                        target.y += (event.location.y - state.drag_start.y) * max.y / thumb.travel;
                    } else {
                        target.x += (event.location.x - state.drag_start.x) * max.x / thumb.travel;
                    }

                    state.scroll_to(target, None);
                    state.sync_observation(frame_time());

                    EventResult {
                        consumed: true,
                        redraw: true,
                        cancellable: false,
                    }
                }
                PointerKind::Up if event.button != PointerButton::Left => {
                    return EventResult::NONE;
                }
                PointerKind::Up | PointerKind::Cancel => {
                    let (current, has_snap) = {
                        let mut state = self.state.borrow_mut();

                        if state.dragging.take().is_none() {
                            return EventResult::NONE;
                        }

                        (state.target, state.snap_behavior.is_active())
                    };

                    if has_snap {
                        let snapped = resolve_snap_for(
                            &self.state,
                            current,
                            current,
                            Point::default(),
                            (0, 0),
                        );
                        let mut state = self.state.borrow_mut();
                        let animation = Animation::ease_out(0.25);

                        state.scroll_to(snapped, Some(&animation));
                        state.fade_indicators();
                        state.sync_observation(frame_time());
                    } else {
                        let mut state = self.state.borrow_mut();

                        state.fade_indicators();
                        state.sync_observation(frame_time());
                    }

                    EventResult {
                        consumed: true,
                        redraw: true,
                        cancellable: false,
                    }
                }
                _ => return EventResult::NONE,
            }
        };

        flush_notifications(&self.state);
        self.moved();

        result
    }

    fn key(&mut self, event: &KeyEvent) -> EventResult {
        if event.kind != KeyKind::Down {
            return EventResult::NONE;
        }

        let result = {
            let mut state = self.state.borrow_mut();
            let page = (state.viewport.height * 0.9).max(LINE);
            let max = state.max_offset();
            let mut target = state.target;

            match event.key {
                Key::Up => target.y -= LINE,
                Key::Down => target.y += LINE,
                Key::PageUp => target.y -= page,
                Key::PageDown => target.y += page,
                Key::Home => target.y = 0.0,
                Key::End => target.y = max.y,
                Key::Left => target.x -= LINE,
                Key::Right => target.x += LINE,
                _ => return EventResult::NONE,
            }

            let animation = Animation::ease_out(0.2);

            if !state.scroll_to(target, Some(&animation)) {
                return EventResult::NONE;
            }

            state.show_indicators();
            state.fade_indicators();
            state.sync_observation(frame_time());

            EventResult {
                consumed: true,
                redraw: true,
                cancellable: false,
            }
        };

        flush_notifications(&self.state);
        self.moved();

        result
    }
}

/// Transparent wrapper element marking its view as an explicit snap alignment target for
/// [`ScrollSnapBehavior::ViewAligned`].
struct ScrollTargetElement;

impl ScrollTargetElement {
    fn content(layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }
}

impl ElementKind for ScrollTargetElement {
    fn name(&self) -> &'static str {
        "ScrollTarget"
    }

    fn is_scroll_target(&self) -> bool {
        true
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
        if let Some(content) = Self::content(layout, id) {
            layout.paint(content, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        path: &mut Vec<ElementId>,
    ) -> bool {
        Self::content(layout, id).is_some_and(|content| layout.hit_test(content, point, path))
    }
}

struct ScrollTargetView {
    content: View,
}

impl ViewNode for ScrollTargetView {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(ScrollTargetElement);

        crate::view::update::watch_owned_children(context, id);

        let child = self.content.lower_owned(context);

        context.tree().attach(id, child);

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
            .and_then(|old| old.downcast_ref::<ScrollTargetView>())
        else {
            return false;
        };

        crate::view::update::update_only_child(&self.content, &old.content, id, context)
    }
}

/// Scroll-related view modifiers.
#[crate::dot_helpers]
pub trait ScrollExt: IntoView + Sized {
    /// Marks this view as an explicit snap alignment boundary for enclosing
    /// [`ScrollView`]s configured with [`ScrollSnapBehavior::ViewAligned`].
    fn scroll_target(self) -> View {
        View::new(ScrollTargetView {
            content: self.into_view(),
        })
    }
}

impl<V: IntoView> ScrollExt for V {}

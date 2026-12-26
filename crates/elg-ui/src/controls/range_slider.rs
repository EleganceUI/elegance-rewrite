//! The range slider: a dual-thumb interval control bound to `(f32, f32)` or `RangeInclusive<f32>`.
//! A style draws the track, active fill segment, and thumbs, which the range slider places itself.

use crate::accessibility::{AccessRole, AccessibilityActionKind, AccessibilitySpec};
use crate::controls::control::{IntoBinding, length_here};
use crate::controls::slider_core::{
    SliderDrag, SliderDragHooks, SliderRange, fraction_for_x, knob_fill, knob_thumb, knob_track,
    track_span,
};
use crate::environment::EnvironmentValues;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Number, Prop};
use crate::events::callback;
use crate::events::event_element::{DisabledKey, InControlKey};
use crate::events::focus_ring::Ring;
use crate::events::target::{EventBinding, HandlerRef};
use crate::events::{EventHandler, EventResult, HoverDelay, KeyEvent, KeyKind, PointerEvent};
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::styles::redacted::{RedactedKey, paint_placeholder, redaction_prop};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_reactive::{Binding, State, untrack};
use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;
use std::rc::Rc;

/// Which thumb of a [`RangeSlider`] is being interacted with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeThumb {
    Low,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    range: SliderRange,
    min_distance: f32,
}

impl Bounds {
    fn new(min: f32, max: f32, step: f32, min_distance: f32) -> Self {
        let range = SliderRange::new(min, max, step);
        let span = (range.max - range.min).max(f32::EPSILON);
        let min_distance = if min_distance.is_finite() {
            min_distance.clamp(0.0, span)
        } else {
            0.0
        };

        Self {
            range,
            min_distance,
        }
    }

    fn normalize(self, low: f32, high: f32) -> (f32, f32) {
        let a = if low.is_finite() {
            low.clamp(self.range.min, self.range.max)
        } else {
            self.range.min
        };
        let b = if high.is_finite() {
            high.clamp(self.range.min, self.range.max)
        } else {
            self.range.max
        };
        let (mut lo, mut hi) = if a <= b { (a, b) } else { (b, a) };

        if hi - lo < self.min_distance {
            hi = (lo + self.min_distance).min(self.range.max);
            lo = (hi - self.min_distance).max(self.range.min);
        }

        (lo, hi)
    }

    fn fraction(self, value: f32) -> f32 {
        self.range.fraction(value)
    }

    fn snap(self, value: f32) -> f32 {
        self.range.settle(value)
    }
}

/// What a [`RangeSliderStyle`] draws its track, active fill, and thumbs from.
#[derive(Clone)]
pub struct RangeSliderConfiguration {
    low_fraction: Rc<dyn Fn() -> f32>,
    high_fraction: Rc<dyn Fn() -> f32>,
    active_thumb: State<RangeThumb>,
    pressed_thumb: State<Option<RangeThumb>>,
    hovered: State<bool>,
    focused: State<bool>,
    enabled: Rc<dyn Fn() -> bool>,
}

impl RangeSliderConfiguration {
    /// Leading thumb position in `0.0..=1.0`. A tracked read.
    pub fn low_fraction(&self) -> f32 {
        (self.low_fraction)()
    }

    /// Trailing thumb position in `0.0..=1.0`. A tracked read.
    pub fn high_fraction(&self) -> f32 {
        (self.high_fraction)()
    }

    /// Which thumb currently owns keyboard/drag focus. A tracked read.
    pub fn active_thumb(&self) -> RangeThumb {
        self.active_thumb.get()
    }

    /// Whether `thumb` is currently being dragged. A tracked read.
    pub fn is_thumb_pressed(&self, thumb: RangeThumb) -> bool {
        self.pressed_thumb.get() == Some(thumb)
    }

    pub fn is_pressed(&self) -> bool {
        self.pressed_thumb.get().is_some()
    }

    pub fn is_hovered(&self) -> bool {
        self.hovered.get()
    }

    pub fn is_focused(&self) -> bool {
        self.focused.get()
    }

    pub fn is_enabled(&self) -> bool {
        (self.enabled)()
    }
}

/// How a range slider looks. The control handles pointer dragging, thumb clamping, keys, and focus;
/// the style draws the track, the active range fill, and the two thumbs.
pub trait RangeSliderStyle: 'static {
    fn make_track(&self, slider: RangeSliderConfiguration) -> View;
    fn make_fill(&self, slider: RangeSliderConfiguration) -> View;
    fn make_thumb(&self, slider: RangeSliderConfiguration, thumb: RangeThumb) -> View;
}

crate::environment::define_style_key! {
    any = AnyRangeSliderStyle,
    key = RangeSliderStyleKey,
    trait = RangeSliderStyle,
    name = "elg.range_slider_style",
    default = KnobRangeSliderStyle::new(),
    any_doc = "A style of range sliders as the environment holds it.",
    key_doc = "The style of the range sliders below, which is read when a range slider is made.",
}

/// The style of the range sliders inside a view.
#[crate::dot_helpers]
pub trait RangeSliderExt: IntoView + Sized {
    fn range_slider_style(self, style: impl RangeSliderStyle) -> View {
        self.environment::<RangeSliderStyleKey>(AnyRangeSliderStyle::new(style))
    }
}

impl<V: IntoView> RangeSliderExt for V {}

/// Deferred binding for a range slider so `RangeInclusive<f32>` does not allocate an adapter
/// binding eagerly in view constructors or on repeated updates.
#[derive(Clone, Copy)]
enum RangeValue {
    Tuple(Binding<(f32, f32)>),
    Inclusive(Binding<RangeInclusive<f32>>),
}

impl RangeValue {
    fn get(self) -> (f32, f32) {
        match self {
            Self::Tuple(binding) => binding.get(),
            Self::Inclusive(binding) => {
                let range = binding.get();
                (*range.start(), *range.end())
            }
        }
    }

    fn set(self, (lo, hi): (f32, f32)) {
        match self {
            Self::Tuple(binding) => binding.set((lo, hi)),
            Self::Inclusive(binding) => binding.set(lo..=hi),
        }
    }
}

type EditingCallback = Rc<dyn Fn(bool)>;

/// A dual-thumb slider bound to an interval (`RangeInclusive<f32>` or `(f32, f32)`).
pub struct RangeSlider {
    value: RangeValue,
    min: Prop<f32>,
    max: Prop<f32>,
    step: Prop<f32>,
    min_distance: Prop<f32>,
    on_editing_changed: Option<EditingCallback>,
}

#[crate::dot_helpers]
impl RangeSlider {
    /// Creates a range slider bound to a `RangeInclusive<f32>` state or binding.
    pub fn new(range: impl IntoBinding<RangeInclusive<f32>>) -> Self {
        Self::with_value(RangeValue::Inclusive(range.into_binding()))
    }

    /// Creates a range slider bound directly to a `(f32, f32)` state or binding.
    pub fn tuple(range: impl IntoBinding<(f32, f32)>) -> Self {
        Self::with_value(RangeValue::Tuple(range.into_binding()))
    }

    fn with_value(value: RangeValue) -> Self {
        Self {
            value,
            min: 0.0_f32.into_prop(),
            max: 1.0_f32.into_prop(),
            step: 0.0_f32.into_prop(),
            min_distance: 0.0_f32.into_prop(),
            on_editing_changed: None,
        }
    }

    /// The value at the leading end (defaults to `0.0`).
    pub fn min(mut self, min: impl IntoProp<f32>) -> Self {
        self.min = min.into_prop();

        self
    }

    /// The value at the trailing end (defaults to `1.0`).
    pub fn max(mut self, max: impl IntoProp<f32>) -> Self {
        self.max = max.into_prop();

        self
    }

    /// Step granularity between allowed values; `0.0` for continuous.
    pub fn step(mut self, step: impl IntoProp<f32>) -> Self {
        self.step = step.into_prop();

        self
    }

    /// Minimum allowed gap between low and high values (defaults to `0.0`).
    pub fn min_distance(mut self, distance: impl IntoProp<f32>) -> Self {
        self.min_distance = distance.into_prop();

        self
    }

    /// Called with `true` when dragging begins and `false` when it ends.
    pub fn on_editing_changed(mut self, action: impl FnMut(bool) + 'static) -> Self {
        self.on_editing_changed = Some(callback::action_of(action));

        self
    }
}

impl IntoView for RangeSlider {
    fn into_view(self) -> View {
        View::new(RangeSliderNode {
            value: self.value,
            min: self.min,
            max: self.max,
            step: self.step,
            min_distance: self.min_distance,
            on_editing_changed: self.on_editing_changed,
        })
    }
}

struct RangeSliderNode {
    value: RangeValue,
    min: Prop<f32>,
    max: Prop<f32>,
    step: Prop<f32>,
    min_distance: Prop<f32>,
    on_editing_changed: Option<EditingCallback>,
}

impl RangeSliderNode {
    fn bounds_prop(&self) -> Prop<Bounds> {
        let (min_p, max_p, step_p, dist_p) = (
            self.min.clone(),
            self.max.clone(),
            self.step.clone(),
            self.min_distance.clone(),
        );

        Prop::from_environment(move |env| {
            Bounds::new(
                min_p.get(env),
                max_p.get(env),
                step_p.get(env),
                dist_p.get(env),
            )
        })
    }

    fn state_prop(&self, bounds_prop: Prop<Bounds>) -> Prop<(Bounds, f32, f32)> {
        let value = self.value;

        Prop::from_environment(move |env| {
            let b = bounds_prop.get(env);
            let (lo, hi) = value.get();
            let (lo, hi) = b.normalize(lo, hi);
            (b, lo, hi)
        })
    }
}

struct Shared {
    value: Cell<RangeValue>,
    bounds: Cell<Bounds>,
    bounds_prop: RefCell<Prop<Bounds>>,
    thumb_width: Cell<f32>,
    active_thumb: State<RangeThumb>,
    pressed_thumb: State<Option<RangeThumb>>,
    hovered: State<bool>,
    focused: State<bool>,
    environment: RefCell<EnvironmentValues>,
    on_editing_changed: RefCell<Option<EditingCallback>>,
    version: State<u64>,
}

impl Shared {
    fn enabled(&self) -> bool {
        let env = self.environment.borrow().clone();

        untrack(|| !env.get::<DisabledKey>() && !env.get::<RedactedKey>())
    }

    fn normalized(&self) -> (f32, f32) {
        let value = self.value.get();
        let (lo, hi) = untrack(|| value.get());

        self.bounds.get().normalize(lo, hi)
    }

    fn set_thumb(&self, thumb: RangeThumb, raw: f32) {
        let b = self.bounds.get();
        let (lo, hi) = self.normalized();
        let snapped = b.snap(raw);
        let next = match thumb {
            RangeThumb::Low => {
                let clamped = snapped.clamp(b.range.min, (hi - b.min_distance).max(b.range.min));
                (clamped, hi)
            }
            RangeThumb::High => {
                let clamped = snapped.clamp((lo + b.min_distance).min(b.range.max), b.range.max);
                (lo, clamped)
            }
        };
        if (next.0 - lo).abs() > 1e-6 || (next.1 - hi).abs() > 1e-6 {
            self.value.get().set(next);
        }
    }

    fn accessibility(self: &Rc<Self>) -> AccessibilitySpec {
        let describe_shared = self.clone();
        let perform_shared = self.clone();

        AccessibilitySpec {
            describe: Some(Rc::new(move |info| {
                let bounds = describe_shared.bounds.get();
                let (lo, hi) = describe_shared.normalized();
                let active = match untrack(|| describe_shared.active_thumb.get()) {
                    RangeThumb::Low => lo,
                    RangeThumb::High => hi,
                };
                let enabled = describe_shared.enabled();

                info.role = AccessRole::Slider;
                info.value = format!("{lo:.2}..={hi:.2}");
                info.numeric = Some(f64::from(active));
                info.minimum = Some(f64::from(bounds.range.min));
                info.maximum = Some(f64::from(bounds.range.max));
                info.step = Some(f64::from(bounds.range.increment()));
                info.disabled = !enabled;
                info.can_adjust = enabled;
                info.can_set_value = enabled;
                info.can_focus = enabled;
            })),
            perform: Some(Rc::new(move |action| {
                if !perform_shared.enabled() {
                    return None;
                }

                let bounds = perform_shared.bounds.get();
                let (lo, hi) = perform_shared.normalized();
                let thumb = untrack(|| perform_shared.active_thumb.get());
                let current = match thumb {
                    RangeThumb::Low => lo,
                    RangeThumb::High => hi,
                };
                let target = match action.kind {
                    AccessibilityActionKind::Increment => current + bounds.range.increment(),
                    AccessibilityActionKind::Decrement => current - bounds.range.increment(),
                    AccessibilityActionKind::SetNumeric => action.number as f32,
                    _ => return None,
                };
                let shared = perform_shared.clone();

                Some(Box::new(move || shared.set_thumb(thumb, target)) as Box<dyn FnOnce()>)
            })),
            ..AccessibilitySpec::default()
        }
    }
}

impl SliderDragHooks<RangeThumb> for Shared {
    fn enabled(&self) -> bool {
        Shared::enabled(self)
    }

    fn pick_target(&self, x: f32, frame: Rect) -> RangeThumb {
        let b = self.bounds.get();
        let (lo, hi) = self.normalized();
        let frac = fraction_for_x(x, frame, self.thumb_width.get());
        let lo_frac = b.fraction(lo);
        let hi_frac = b.fraction(hi);
        let dist_lo = (frac - lo_frac).abs();
        let dist_hi = (frac - hi_frac).abs();

        if (dist_lo - dist_hi).abs() < 1e-4 {
            if frac > hi_frac {
                RangeThumb::High
            } else {
                RangeThumb::Low
            }
        } else if dist_lo < dist_hi {
            RangeThumb::Low
        } else {
            RangeThumb::High
        }
    }

    fn on_activate(&self, target: RangeThumb) {
        self.active_thumb.set(target);
    }

    fn on_pressed(&self, target: Option<RangeThumb>) {
        self.pressed_thumb.set(target);
    }

    fn on_editing(&self, editing: bool) {
        let cb = self.on_editing_changed.borrow().clone();

        if let Some(cb) = cb {
            cb(editing);
        }
    }

    fn write_at(&self, target: RangeThumb, x: f32, frame: Rect) {
        let b = self.bounds.get();
        let frac = fraction_for_x(x, frame, self.thumb_width.get());

        self.set_thumb(target, b.range.value_at(frac));
    }
}

struct RangeSliderHandler {
    shared: Rc<Shared>,
    drag: SliderDrag<RangeThumb>,
}

impl EventHandler for RangeSliderHandler {
    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        self.drag.handle_pointer(event, frame, self.shared.as_ref())
    }

    fn hover(&mut self, inside: bool) -> EventResult {
        self.shared.hovered.set(inside);
        EventResult::NONE
    }

    fn hover_delay(&self) -> Option<HoverDelay> {
        Some(HoverDelay::default())
    }

    fn focusable(&self) -> bool {
        self.shared.enabled()
    }

    fn focus(&mut self, focused: bool) -> EventResult {
        self.shared.focused.set(focused);
        EventResult {
            consumed: false,
            redraw: true,
            cancellable: false,
        }
    }

    fn key(&mut self, event: &KeyEvent) -> EventResult {
        if event.kind != KeyKind::Down || !self.shared.enabled() {
            return EventResult::NONE;
        }

        let thumb = if event.modifiers.shift {
            RangeThumb::High
        } else {
            untrack(|| self.shared.active_thumb.get())
        };
        let b = self.shared.bounds.get();
        let (lo, hi) = self.shared.normalized();
        let current = match thumb {
            RangeThumb::Low => lo,
            RangeThumb::High => hi,
        };
        let Some(next) = b.range.key_target(current, event.key) else {
            return EventResult::NONE;
        };

        self.shared.active_thumb.set(thumb);
        self.shared.set_thumb(thumb, next);

        EventResult {
            consumed: true,
            redraw: true,
            cancellable: false,
        }
    }
}

struct RangeSliderElement {
    shared: Rc<Shared>,
    binding: EventBinding,
    focus: Option<(crate::events::focus::FocusManager, Ring)>,
    access: Option<AccessibilitySpec>,
    default_width: f32,
    redacted: Option<ShapeStyle>,
}

impl ElementKind for RangeSliderElement {
    fn name(&self) -> &'static str {
        "RangeSlider"
    }

    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        if let Some(describe) = self
            .access
            .as_ref()
            .and_then(|access| access.describe.as_ref())
        {
            describe(info);
        }
    }

    fn accessibility_action(
        &mut self,
        action: &crate::accessibility::AccessibilityAction,
    ) -> Option<Box<dyn FnOnce()>> {
        self.access
            .as_ref()
            .and_then(|access| access.perform.as_ref())
            .and_then(|perform| perform(action))
    }

    fn event_binding(&self) -> Option<EventBinding> {
        Some(self.binding.clone())
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        let children = layout.children(id);
        let (track, low_thumb, high_thumb) = match children.as_slice() {
            [t, _, lo, hi, ..] => (*t, *lo, *hi),
            _ => return Size::default(),
        };

        let lo_size = layout.size_that_fits(low_thumb, ProposedSize::default());
        let hi_size = layout.size_that_fits(high_thumb, ProposedSize::default());
        let thumb_w = lo_size.width.max(hi_size.width);
        let thumb_h = lo_size.height.max(hi_size.height);
        self.shared.thumb_width.set(thumb_w);

        let width = proposal
            .width
            .filter(|w| w.is_finite())
            .unwrap_or(self.default_width);
        let track_size = layout.size_that_fits(
            track,
            ProposedSize {
                width: Some((width - thumb_w).max(0.0)),
                height: None,
            },
        );
        let height = thumb_h.max(track_size.height);

        Size::new(width.max(thumb_w), height)
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        _proposal: ProposedSize,
    ) {
        let children = layout.children(id);
        let (track, fill, low_thumb, high_thumb) = match children.as_slice() {
            [t, f, lo, hi, ..] => (*t, *f, *lo, *hi),
            _ => return,
        };

        let lo_size = layout.size_that_fits(low_thumb, ProposedSize::default());
        let hi_size = layout.size_that_fits(high_thumb, ProposedSize::default());
        let thumb_w = lo_size.width.max(hi_size.width);
        self.shared.thumb_width.set(thumb_w);

        let b = self.shared.bounds.get();
        let (lo, hi) = self.shared.normalized();
        let lo_frac = b.fraction(lo);
        let hi_frac = b.fraction(hi);
        let (start, travel) = track_span(bounds, thumb_w);
        let lo_cx = start + lo_frac * travel;
        let hi_cx = start + hi_frac * travel;

        let along = ProposedSize {
            width: Some(travel),
            height: None,
        };
        let track_size = layout.size_that_fits(track, along);
        let track_y = bounds.y + (bounds.height - track_size.height) * 0.5;
        layout.place(
            track,
            Point::new(start, track_y),
            ProposedSize {
                width: Some(travel),
                height: Some(track_size.height),
            },
        );

        let fill_w = (hi_cx - lo_cx).max(0.0);
        let fill_size = layout.size_that_fits(
            fill,
            ProposedSize {
                width: Some(fill_w),
                height: None,
            },
        );
        let fill_y = bounds.y + (bounds.height - fill_size.height) * 0.5;
        layout.place(
            fill,
            Point::new(lo_cx, fill_y),
            ProposedSize {
                width: Some(fill_w),
                height: Some(fill_size.height),
            },
        );

        layout.place(
            low_thumb,
            Point::new(
                lo_cx - lo_size.width * 0.5,
                bounds.y + (bounds.height - lo_size.height) * 0.5,
            ),
            ProposedSize {
                width: Some(lo_size.width),
                height: Some(lo_size.height),
            },
        );
        layout.place(
            high_thumb,
            Point::new(
                hi_cx - hi_size.width * 0.5,
                bounds.y + (bounds.height - hi_size.height) * 0.5,
            ),
            ProposedSize {
                width: Some(hi_size.width),
                height: Some(hi_size.height),
            },
        );
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(fill) = &self.redacted {
            let frame = layout.frame_of(id);
            let bar_h = (frame.height * 0.45).clamp(6.0, frame.height);
            let y = frame.y + (frame.height - bar_h) * 0.5;

            paint_placeholder(
                Rect::new(frame.x, y, frame.width, bar_h),
                fill,
                bar_h * 0.5,
                list,
            );

            return;
        }

        let children = layout.children(id);
        let (track, fill, low_thumb, high_thumb) = match children.as_slice() {
            [t, f, lo, hi, ..] => (*t, *f, *lo, *hi),
            _ => return,
        };

        layout.paint(track, list);
        layout.paint(fill, list);

        // Paint the active thumb on top so overlapping thumbs show the one being adjusted.
        if untrack(|| self.shared.active_thumb.get()) == RangeThumb::Low {
            layout.paint(high_thumb, list);
            layout.paint(low_thumb, list);
        } else {
            layout.paint(low_thumb, list);
            layout.paint(high_thumb, list);
        }

        if let Some((focus, ring)) = &self.focus {
            ring.paint(focus, id, layout.frame_of(id), None, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        _: &mut Vec<ElementId>,
    ) -> bool {
        crate::events::contains(layout.frame_of(id), point)
    }
}

impl ViewNode for RangeSliderNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let environment = context.environment().clone();
        let style = untrack(|| environment.get::<RangeSliderStyleKey>());
        let bounds_prop = self.bounds_prop();
        let initial_bounds = untrack(|| bounds_prop.get(&environment));

        let shared = Rc::new(Shared {
            value: Cell::new(self.value),
            bounds: Cell::new(initial_bounds),
            bounds_prop: RefCell::new(bounds_prop.clone()),
            thumb_width: Cell::new(18.0),
            active_thumb: State::new(RangeThumb::Low),
            pressed_thumb: State::new(None),
            hovered: State::new(false),
            focused: State::new(false),
            environment: RefCell::new(environment.clone()),
            on_editing_changed: RefCell::new(self.on_editing_changed.clone()),
            version: State::new(0),
        });

        let config = RangeSliderConfiguration {
            low_fraction: {
                let shared = shared.clone();
                Rc::new(move || {
                    shared.version.get();
                    let value = shared.value.get();
                    let bounds_prop = shared.bounds_prop.borrow().clone();
                    let env = shared.environment.borrow().clone();
                    let (lo, hi) = value.get();
                    let b = bounds_prop.get(&env);
                    let (lo, _) = b.normalize(lo, hi);
                    b.fraction(lo)
                })
            },
            high_fraction: {
                let shared = shared.clone();
                Rc::new(move || {
                    shared.version.get();
                    let value = shared.value.get();
                    let bounds_prop = shared.bounds_prop.borrow().clone();
                    let env = shared.environment.borrow().clone();
                    let (lo, hi) = value.get();
                    let b = bounds_prop.get(&env);
                    let (_, hi) = b.normalize(lo, hi);
                    b.fraction(hi)
                })
            },
            active_thumb: shared.active_thumb,
            pressed_thumb: shared.pressed_thumb,
            hovered: shared.hovered,
            focused: shared.focused,
            enabled: {
                let shared = shared.clone();
                Rc::new(move || {
                    shared.version.get();
                    let env = shared.environment.borrow().clone();
                    !env.get::<DisabledKey>()
                })
            },
        };

        let handler: HandlerRef = Rc::new(RefCell::new(RangeSliderHandler {
            shared: shared.clone(),
            drag: SliderDrag::default(),
        }));
        let focus = untrack(|| Ring::focus_of(&environment));
        let access = shared.accessibility();
        let id = context.tree().insert(RangeSliderElement {
            shared,
            binding: EventBinding {
                handler,
                enabled: true,
                filtered: false,
                environment: environment.clone(),
            },
            focus: focus.map(|f| (f, untrack(|| Ring::of(&environment)))),
            access: Some(access),
            default_width: 0.0,
            redacted: None,
        });

        context.bind_as(
            id,
            "enabled",
            Prop::from_environment(|env| !env.get::<DisabledKey>() && !env.get::<RedactedKey>()),
            |el: &mut RangeSliderElement, enabled| {
                el.binding.enabled = enabled;
                Change::None
            },
        );

        context.bind_as(
            id,
            "redacted",
            redaction_prop(),
            |el: &mut RangeSliderElement, redacted| {
                if el.redacted == redacted {
                    return Change::None;
                }

                el.redacted = redacted;

                Change::Paint
            },
        );

        context.bind_as(
            id,
            "default_width",
            Prop::from_environment(|env| env.token_length("classic.size.slider.default_width")),
            |el: &mut RangeSliderElement, width| {
                if el.default_width == width {
                    return Change::None;
                }

                el.default_width = width;

                Change::Layout
            },
        );

        context.bind_as(
            id,
            "ring",
            Ring::prop(),
            |el: &mut RangeSliderElement, ring| match &mut el.focus {
                Some((_, current)) if *current != ring => {
                    *current = ring;

                    Change::Paint
                }
                _ => Change::None,
            },
        );

        context.bind_as(
            id,
            "state",
            self.state_prop(bounds_prop),
            move |el: &mut RangeSliderElement, (b, _, _)| {
                el.shared.bounds.set(b);
                Change::Layout
            },
        );

        let mut inside = environment;
        inside.set::<InControlKey>(true);
        let child_ctx = context.with_environment(inside).with_spacer_axis(None);

        let track = style.0.make_track(config.clone()).lower(&child_ctx);
        let fill = style.0.make_fill(config.clone()).lower(&child_ctx);
        let low = style
            .0
            .make_thumb(config.clone(), RangeThumb::Low)
            .lower(&child_ctx);
        let high = style
            .0
            .make_thumb(config, RangeThumb::High)
            .lower(&child_ctx);

        let tree = context.tree();
        tree.attach(id, track);
        tree.attach(id, fill);
        tree.attach(id, low);
        tree.attach(id, high);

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
            .and_then(|old| old.downcast_ref::<RangeSliderNode>())
            .is_none()
        {
            return false;
        }

        let environment = context.environment().clone();
        let focus = untrack(|| Ring::focus_of(&environment));
        let mut shared: Option<Rc<Shared>> = None;

        context.tree().update_kind::<RangeSliderElement>(id, |el| {
            el.binding.environment = environment.clone();
            el.focus = focus
                .clone()
                .map(|f| (f, untrack(|| Ring::of(&environment))));
            shared = Some(el.shared.clone());
            Change::None
        });

        let Some(shared) = shared else {
            return false;
        };

        let bounds_prop = self.bounds_prop();

        shared.value.set(self.value);
        *shared.bounds_prop.borrow_mut() = bounds_prop.clone();
        *shared.environment.borrow_mut() = environment;
        *shared.on_editing_changed.borrow_mut() = self.on_editing_changed.clone();

        let mut ok = context.rebind::<RangeSliderElement, bool>(
            id,
            "enabled",
            Prop::from_environment(|env| !env.get::<DisabledKey>() && !env.get::<RedactedKey>()),
        );
        ok &= context.rebind::<RangeSliderElement, Option<ShapeStyle>>(
            id,
            "redacted",
            redaction_prop(),
        );
        ok &= context.rebind::<RangeSliderElement, f32>(
            id,
            "default_width",
            Prop::from_environment(|env| env.token_length("classic.size.slider.default_width")),
        );
        ok &= context.rebind::<RangeSliderElement, Ring>(id, "ring", Ring::prop());
        ok &= context.rebind::<RangeSliderElement, (Bounds, f32, f32)>(
            id,
            "state",
            self.state_prop(bounds_prop),
        );

        shared.version.set(shared.version.peek() + 1);

        ok
    }
}

/// The default range slider style, visually matching [`KnobSliderStyle`](crate::KnobSliderStyle).
#[derive(Clone, Default)]
pub struct KnobRangeSliderStyle {
    track: Option<Prop<Color>>,
    fill: Option<Prop<Color>>,
    thickness: Option<f32>,
    thumb_size: Option<f32>,
}

#[crate::dot_helpers]
impl KnobRangeSliderStyle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn track_color(mut self, color: impl IntoProp<Color>) -> Self {
        self.track = Some(color.into_prop());

        self
    }

    pub fn fill_color(mut self, color: impl IntoProp<Color>) -> Self {
        self.fill = Some(color.into_prop());

        self
    }

    pub fn thickness(mut self, thickness: impl Number) -> Self {
        let t = thickness.to_f32();
        self.thickness = Some(if t.is_finite() { t.max(1.0) } else { 4.0 });

        self
    }

    pub fn thumb_size(mut self, size: impl Number) -> Self {
        let s = size.to_f32();
        self.thumb_size = Some(if s.is_finite() { s.max(8.0) } else { 18.0 });

        self
    }

    fn resolved_thickness(&self) -> f32 {
        self.thickness
            .unwrap_or_else(|| length_here("classic.size.slider.track_thickness"))
    }

    fn resolved_thumb(&self) -> f32 {
        self.thumb_size
            .unwrap_or_else(|| length_here("classic.size.slider.knob"))
    }
}

impl RangeSliderStyle for KnobRangeSliderStyle {
    fn make_track(&self, _: RangeSliderConfiguration) -> View {
        knob_track(self.track.clone(), self.resolved_thickness())
    }

    fn make_fill(&self, slider: RangeSliderConfiguration) -> View {
        knob_fill(
            self.fill.clone(),
            self.resolved_thickness(),
            Rc::new(move || slider.is_enabled()),
        )
    }

    fn make_thumb(&self, slider: RangeSliderConfiguration, thumb: RangeThumb) -> View {
        let (enabled, pressed, hovered) = (slider.clone(), slider.clone(), slider);

        knob_thumb(
            self.resolved_thumb(),
            Rc::new(move || enabled.is_enabled()),
            Rc::new(move || pressed.is_thumb_pressed(thumb)),
            Rc::new(move || hovered.is_hovered()),
        )
    }
}

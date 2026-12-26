//! The progress indicator: how far along something is, or that it is busy. A style draws it; the
//! built-in ones are a bar and a ring.
//!
//! Without a fraction, the default style is a ring of 20 points with a line of 3 points, in the
//! tint, that makes one turn a second at a constant speed. With one it is a bar as wide as it is
//! offered (160 points where the width is open) and 6 points tall, filled with the tint to the
//! fraction on a track in the outline colour. The sizes are the tokens
//! `classic.size.progress.*` and `classic.stroke.progress.ring_line`.

use crate::environment::EnvironmentValues;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::paint::DisplayList;
use crate::graphics::shapes::stroke_command;
use crate::layout::Layout;
use crate::styles::theme::{ThemeColor, TintKey};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::Animated;
use elg_core::seconds_now;
use elg_geometry::{CornerRadii, LineCap, Path, Point, ProposedSize, Rect, Size, StrokeStyle};
use elg_paint::{Color, ShapeStyle};
use elg_reactive::{State, untrack};
use elg_render::display::{Clip, Command, RectCommand};
use std::cell::RefCell;
use std::f32::consts::TAU;
use std::rc::Rc;

/// How long the ring that shows activity takes to turn once, in seconds.
pub const RING_PERIOD: f64 = 1.0;
/// Fraction of a full turn covered by the indeterminate spinning ring arc by default.
pub const RING_SWEEP: f32 = 0.25;
/// How long a segment of the bar that shows activity takes to cross it, in seconds.
const BAR_PERIOD: f64 = 1.4;

struct ProgressShared {
    fraction: RefCell<Prop<Option<f32>>>,
    environment: RefCell<EnvironmentValues>,
    version: State<u64>,
}

impl ProgressShared {
    fn fraction_now(&self) -> Option<f32> {
        self.version.get();

        let (fraction, environment) = (
            self.fraction.borrow().clone(),
            self.environment.borrow().clone(),
        );

        fraction.get(&environment)
    }
}

/// What a [`ProgressStyle`] draws from.
#[derive(Clone)]
pub struct ProgressConfiguration {
    shared: Rc<ProgressShared>,
}

impl ProgressConfiguration {
    /// How far along it is, from 0 to 1; none while that is not known. A tracked read.
    pub fn fraction(&self) -> Option<f32> {
        self.shared.fraction_now()
    }

    /// The fraction as a prop, to give to what draws it.
    pub fn fraction_prop(&self) -> Prop<Option<f32>> {
        let shared = self.shared.clone();

        Prop::from_fn(move || shared.fraction_now())
    }
}

/// How a progress indicator looks.
pub trait ProgressStyle: 'static {
    /// The appearance of an indicator, made once for it, where the environment of the indicator is
    /// current.
    fn make_body(&self, progress: ProgressConfiguration) -> View;
}

crate::environment::define_style_key! {
    any = AnyProgressStyle,
    key = ProgressStyleKey,
    trait = ProgressStyle,
    name = "elg.progress_style",
    default = DefaultProgressStyle,
    any_doc = "A style of progress indicators as the environment holds it.",
    key_doc = "The style of the progress indicators below, which is read when one is made.",
}

/// The style of the progress indicators inside a view.
#[crate::dot_helpers]
pub trait ProgressExt: IntoView + Sized {
    fn progress_style(self, style: impl ProgressStyle) -> View {
        self.environment::<ProgressStyleKey>(AnyProgressStyle::new(style))
    }
}

impl<V: IntoView> ProgressExt for V {}

/// How far along something is, or that it is busy. Its look is the style's.
#[derive(Clone)]
pub struct Progress {
    fraction: Prop<Option<f32>>,
}

impl Progress {
    /// A progress that is `fraction` of the way, from 0 to 1.
    pub fn new(fraction: impl IntoProp<f32>) -> Self {
        let fraction = fraction.into_prop();

        Self::optional(Prop::from_environment(move |environment| {
            Some(fraction.get(environment))
        }))
    }

    /// A progress that is `fraction` of the way, or busy while that is none.
    pub fn optional(fraction: impl IntoProp<Option<f32>>) -> Self {
        Self {
            fraction: fraction.into_prop(),
        }
    }

    /// A progress that shows activity of unknown length.
    pub fn indeterminate() -> Self {
        Self::optional(None)
    }
}

impl Default for Progress {
    fn default() -> Self {
        Self::indeterminate()
    }
}

impl IntoView for Progress {
    fn into_view(self) -> View {
        View::new(self)
    }
}

impl ViewNode for Progress {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let environment = context.environment().clone();
        let style = untrack(|| environment.get::<ProgressStyleKey>());
        let shared = Rc::new(ProgressShared {
            fraction: RefCell::new(self.fraction.clone()),
            environment: RefCell::new(environment),
            version: State::new(0),
        });
        let body = style.0.make_body(ProgressConfiguration {
            shared: shared.clone(),
        });
        let id = body.lower(context);

        context.tree().keep_binding(id, "progress_shared", shared);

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
            .and_then(|old| old.downcast_ref::<Progress>())
            .is_none()
        {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "progress_shared")
            .and_then(|entry| entry.downcast::<ProgressShared>().ok())
        else {
            return false;
        };

        *shared.fraction.borrow_mut() = self.fraction.clone();
        *shared.environment.borrow_mut() = context.environment().clone();
        shared.version.set(shared.version.peek() + 1);

        true
    }
}

/// What a built-in style draws.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// A bar, whatever the fraction.
    Bar,
    /// A ring, whatever the fraction.
    Ring,
    /// A bar with a fraction and a ring without.
    Default,
}

/// The sizes of the indicator, from what the style says and the tokens.
#[derive(Clone, Copy, PartialEq)]
struct Metrics {
    thickness: f32,
    default_width: f32,
    diameter: f32,
    line_width: f32,
}

#[derive(Clone)]
struct Indicator {
    look: Look,
    thickness: Option<f32>,
    diameter: Option<f32>,
    line_width: Option<f32>,
    ring_sweep: f32,
    ring_period: f64,
    track: Prop<Color>,
    fill: Option<Prop<Color>>,
    fraction: Prop<Option<f32>>,
}

impl Indicator {
    fn metrics(&self) -> Prop<Metrics> {
        let (thickness, diameter, line_width) = (self.thickness, self.diameter, self.line_width);
        let finite_non_negative = |value: f32| {
            if value.is_finite() {
                value.max(0.0)
            } else {
                0.0
            }
        };

        Prop::from_environment(move |environment| Metrics {
            thickness: finite_non_negative(thickness.unwrap_or_else(|| {
                environment.token_length("classic.size.progress.linear_thickness")
            })),
            default_width: finite_non_negative(
                environment.token_length("classic.size.progress.default_width"),
            ),
            diameter: finite_non_negative(diameter.unwrap_or_else(|| {
                environment.token_length("classic.size.progress.ring_diameter")
            })),
            line_width: finite_non_negative(
                line_width.unwrap_or_else(|| {
                    environment.token_length("classic.stroke.progress.ring_line")
                }),
            ),
        })
    }
}

impl ViewNode for Indicator {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(IndicatorElement {
            look: self.look,
            metrics: Metrics {
                thickness: 0.0,
                default_width: 0.0,
                diameter: 0.0,
                line_width: 0.0,
            },
            ring_sweep: self.ring_sweep,
            ring_period: self.ring_period,
            fraction: None,
            shown: Animated::new(0.0),
            track: Color::CLEAR,
            fill: Color::CLEAR,
        });

        context.bind_as(
            id,
            "metrics",
            self.metrics(),
            |element: &mut IndicatorElement, metrics| {
                if element.metrics == metrics {
                    return Change::None;
                }

                element.metrics = metrics;

                Change::Layout
            },
        );

        context.bind_animated_as(
            id,
            "fraction",
            self.fraction.clone(),
            |element: &mut IndicatorElement, fraction, animation| {
                // Nothing is as far along as a fraction that is not a number.
                let fraction = fraction.map(|fraction| {
                    if fraction.is_nan() {
                        0.0
                    } else {
                        fraction.clamp(0.0, 1.0)
                    }
                });

                if element.fraction == fraction {
                    return Change::None;
                }

                let was_ring = element.is_ring();
                let was_determinate = element.fraction.is_some();

                element.fraction = fraction;

                // Becoming determinate starts from the value, and does not slide from the last one.
                if let Some(fraction) = fraction {
                    element
                        .shown
                        .set(fraction, animation.filter(|_| was_determinate));
                }

                // A ring and a bar are not the same size.
                if was_ring == element.is_ring() {
                    Change::Paint
                } else {
                    Change::Layout
                }
            },
        );

        context.bind_as(
            id,
            "track",
            self.track.clone(),
            |element: &mut IndicatorElement, color| {
                if element.track == color {
                    return Change::None;
                }

                element.track = color;

                Change::Paint
            },
        );

        let fill = self
            .fill
            .clone()
            .unwrap_or_else(|| Prop::from_environment(|environment| environment.get::<TintKey>()));

        context.bind_as(id, "fill", fill, |element: &mut IndicatorElement, color| {
            if element.fill == color {
                return Change::None;
            }

            element.fill = color;

            Change::Paint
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
        if old
            .as_any()
            .and_then(|old| old.downcast_ref::<Indicator>())
            .is_none()
        {
            return false;
        }

        let mut matched = false;
        let look = self.look;
        let ring_sweep = self.ring_sweep;
        let ring_period = self.ring_period;

        context
            .tree()
            .update_kind::<IndicatorElement>(id, |element| {
                matched = true;

                let look_changed = element.look != look;
                let ring_changed =
                    element.ring_sweep != ring_sweep || element.ring_period != ring_period;

                element.look = look;
                element.ring_sweep = ring_sweep;
                element.ring_period = ring_period;

                if look_changed {
                    Change::Layout
                } else if ring_changed {
                    Change::Paint
                } else {
                    Change::None
                }
            });

        if !matched {
            return false;
        }

        let fill = self
            .fill
            .clone()
            .unwrap_or_else(|| Prop::from_environment(|environment| environment.get::<TintKey>()));

        let mut ok = context.rebind::<IndicatorElement, Metrics>(id, "metrics", self.metrics());
        ok &=
            context.rebind::<IndicatorElement, Option<f32>>(id, "fraction", self.fraction.clone());
        ok &= context.rebind::<IndicatorElement, Color>(id, "track", self.track.clone());
        ok &= context.rebind::<IndicatorElement, Color>(id, "fill", fill);

        ok
    }
}

struct IndicatorElement {
    look: Look,
    metrics: Metrics,
    ring_sweep: f32,
    ring_period: f64,
    /// From 0 to 1; none while busy.
    fraction: Option<f32>,
    /// What the bar or the ring shows while there is a fraction: it glides to it when it changes
    /// in an animation.
    shown: Animated<f32>,
    track: Color,
    fill: Color,
}

impl IndicatorElement {
    fn is_ring(&self) -> bool {
        match self.look {
            Look::Bar => false,
            Look::Ring => true,
            Look::Default => self.fraction.is_none(),
        }
    }
}

fn capsule(rect: Rect, color: Color) -> Command {
    Command::Rect(RectCommand {
        rect,
        radii: CornerRadii::all(rect.width.min(rect.height) / 2.0),
        fill: ShapeStyle::Color(color),
        border: Color::CLEAR,
        border_width: 0.0,
    })
}

impl ElementKind for IndicatorElement {
    fn name(&self) -> &'static str {
        "Progress"
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        if self.is_ring() {
            return Size::new(self.metrics.diameter, self.metrics.diameter);
        }

        let width = proposal
            .width
            .filter(|width| width.is_finite())
            .unwrap_or(self.metrics.default_width);

        Size::new(width, self.metrics.thickness)
    }

    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        info.role = crate::accessibility::AccessRole::Progress;

        // Busy: no number.
        if let Some(fraction) = self.fraction {
            info.numeric = Some(f64::from(fraction.clamp(0.0, 1.0)));
            info.minimum = Some(0.0);
            info.maximum = Some(1.0);
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame = layout.frame_of(id);

        // Busy: another frame is needed after each one.
        list.animating |= self.fraction.is_none() || self.shown.animating();

        if self.is_ring() {
            self.paint_ring(frame, list);
        } else {
            self.paint_bar(frame, list);
        }
    }
}

impl IndicatorElement {
    fn paint_bar(&self, frame: Rect, list: &mut DisplayList) {
        list.commands.push(capsule(frame, self.track));

        match self.fraction.map(|_| self.shown.current().clamp(0.0, 1.0)) {
            Some(fraction) => {
                let width = frame.width * fraction;

                if width > 0.0 {
                    // Never narrower than the bar is tall (or wider than the bar itself), so the
                    // ends stay round without overflowing narrow frames.
                    let width = width.max(frame.height).min(frame.width);

                    list.commands.push(capsule(
                        Rect::new(frame.x, frame.y, width, frame.height),
                        self.fill,
                    ));
                }
            }
            None => self.paint_sweep(frame, list),
        }
    }

    /// A segment sweeping across, easing in and out each time.
    fn paint_sweep(&self, frame: Rect, list: &mut DisplayList) {
        let t = ((seconds_now() % BAR_PERIOD) / BAR_PERIOD) as f32;
        let eased = t * t * (3.0 - 2.0 * t);
        let segment = frame.width * 0.3;
        let x = frame.x - segment + (frame.width + segment) * eased;

        list.commands.push(Command::Clip(Clip {
            rect: frame,
            radii: CornerRadii::all(frame.height / 2.0),
            children: vec![capsule(
                Rect::new(x, frame.y, segment, frame.height),
                self.fill,
            )],
        }));
    }

    fn paint_ring(&self, frame: Rect, list: &mut DisplayList) {
        let line = self
            .metrics
            .line_width
            .min(frame.width.min(frame.height) / 2.0);
        let radius = ((frame.width.min(frame.height) - line) / 2.0).max(0.0);
        let center = Point::new(frame.width / 2.0, frame.height / 2.0);
        let origin = Point::new(frame.x, frame.y);
        let track = StrokeStyle {
            width: line,
            ..StrokeStyle::default()
        };
        let stroke = StrokeStyle {
            width: line,
            cap: LineCap::Round,
            ..StrokeStyle::default()
        };

        let mut circle = Path::new();

        circle.add_circle(center, radius);

        list.commands.extend(stroke_command(
            &circle, &track, self.track, origin, list.scale,
        ));

        // In turns, clockwise from the top.
        let period = self.ring_period;
        let (start, sweep) = match self.fraction.map(|_| self.shown.current().clamp(0.0, 1.0)) {
            Some(fraction) => (0.0, fraction),
            None => (((seconds_now() % period) / period) as f32, self.ring_sweep),
        };

        if sweep <= 0.0 {
            return;
        }

        let steps = ((sweep * 64.0).ceil() as usize).clamp(2, 64);
        let mut arc = Path::new();

        for step in 0..=steps {
            let turn = start + sweep * step as f32 / steps as f32;
            let angle = (turn - 0.25) * TAU;
            let point = Point::new(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            );

            if step == 0 {
                arc.move_to(point);
            } else {
                arc.line_to(point);
            }
        }

        list.commands
            .extend(stroke_command(&arc, &stroke, self.fill, origin, list.scale));
    }
}

/// What a built-in style draws: the options it leaves out are the track in the outline colour,
/// the fill in the tint, and the sizes of the tokens.
fn indicator(
    look: Look,
    sizes: (Option<f32>, Option<f32>, Option<f32>),
    ring: (f32, f64),
    colors: (Option<Prop<Color>>, Option<Prop<Color>>),
    progress: ProgressConfiguration,
) -> View {
    let (thickness, diameter, line_width) = sizes;
    let (ring_sweep, ring_period) = ring;
    let (track, fill) = colors;

    View::new(Indicator {
        look,
        thickness,
        diameter,
        line_width,
        ring_sweep,
        ring_period,
        track: track.unwrap_or_else(|| ThemeColor::Outline.into_prop()),
        fill,
        fraction: progress.fraction_prop(),
    })
}

/// A bar as wide as it is offered, filled to the fraction; while busy, with a segment sweeping
/// across it.
#[derive(Clone, Default)]
pub struct LinearProgressStyle {
    track: Option<Prop<Color>>,
    fill: Option<Prop<Color>>,
    thickness: Option<f32>,
}

#[crate::dot_helpers]
impl LinearProgressStyle {
    pub fn new() -> Self {
        Self::default()
    }

    /// The colour behind the fill.
    pub fn track(mut self, color: impl IntoProp<Color>) -> Self {
        self.track = Some(color.into_prop());

        self
    }

    /// The colour of the fill, instead of the tint.
    pub fn fill(mut self, color: impl IntoProp<Color>) -> Self {
        self.fill = Some(color.into_prop());

        self
    }

    /// The height of the bar, in points.
    pub fn thickness(mut self, thickness: impl Number) -> Self {
        let thickness = thickness.to_f32();
        self.thickness = Some(thickness);

        self
    }
}

impl ProgressStyle for LinearProgressStyle {
    fn make_body(&self, progress: ProgressConfiguration) -> View {
        indicator(
            Look::Bar,
            (self.thickness, None, None),
            (RING_SWEEP, RING_PERIOD),
            (self.track.clone(), self.fill.clone()),
            progress,
        )
    }
}

/// A ring filled clockwise from the top to the fraction; while busy, with an arc turning round it.
#[derive(Clone, Default)]
pub struct CircularProgressStyle {
    track: Option<Prop<Color>>,
    fill: Option<Prop<Color>>,
    size: Option<f32>,
    line_width: Option<f32>,
    sweep: Option<f32>,
    period: Option<f64>,
}

#[crate::dot_helpers]
impl CircularProgressStyle {
    pub fn new() -> Self {
        Self::default()
    }

    /// The colour of the ring behind the fill.
    pub fn track(mut self, color: impl IntoProp<Color>) -> Self {
        self.track = Some(color.into_prop());

        self
    }

    /// The colour of the fill, instead of the tint.
    pub fn fill(mut self, color: impl IntoProp<Color>) -> Self {
        self.fill = Some(color.into_prop());

        self
    }

    /// The diameter of the ring, in points.
    pub fn size(mut self, size: impl Number) -> Self {
        let size = size.to_f32();
        self.size = Some(size);

        self
    }

    /// The width of the line of the ring, in points.
    pub fn line_width(mut self, width: impl Number) -> Self {
        let width = width.to_f32();
        self.line_width = Some(width);

        self
    }

    /// Length of the indeterminate spinning arc as a fraction of a full turn (`0.0..=1.0`,
    /// defaults to [`RING_SWEEP`]). Non-finite values fall back to the default.
    pub fn sweep(mut self, sweep: impl Number) -> Self {
        let sweep = sweep.to_f32();
        self.sweep = sweep.is_finite().then(|| sweep.clamp(0.0, 1.0));

        self
    }

    /// Duration of one full revolution of the indeterminate arc, in seconds (defaults to
    /// [`RING_PERIOD`]). Non-finite or non-positive values fall back to the default.
    pub fn period(mut self, seconds: impl Number) -> Self {
        let seconds = f64::from(seconds.to_f32());
        self.period = (seconds.is_finite() && seconds > 0.0).then_some(seconds);

        self
    }
}

impl ProgressStyle for CircularProgressStyle {
    fn make_body(&self, progress: ProgressConfiguration) -> View {
        indicator(
            Look::Ring,
            (None, self.size, self.line_width),
            (
                self.sweep.unwrap_or(RING_SWEEP),
                self.period.unwrap_or(RING_PERIOD),
            ),
            (self.track.clone(), self.fill.clone()),
            progress,
        )
    }
}

/// What a progress indicator is when no style is set: the bar of [`LinearProgressStyle`] with a
/// fraction, and the ring of [`CircularProgressStyle`] without.
#[derive(Clone, Copy)]
pub struct DefaultProgressStyle;

impl ProgressStyle for DefaultProgressStyle {
    fn make_body(&self, progress: ProgressConfiguration) -> View {
        indicator(
            Look::Default,
            (None, None, None),
            (RING_SWEEP, RING_PERIOD),
            (None, None),
            progress,
        )
    }
}

//! Shared range math, pointer drag/touch-deferral state machine, track geometry, and classic knob
//! visuals for [`Slider`](crate::Slider) and [`RangeSlider`](crate::RangeSlider).

use crate::controls::control::{length_here, shadow_here};
use crate::environment::EnvironmentValues;
use crate::environment::prop::{IntoProp, Prop};
use crate::events::gestures::{AxisDragTracker, AxisDragUpdate, DragAxis};
use crate::events::{EventResult, PointerEvent, PointerKind, contains};
use crate::graphics::decoration::DecorationExt;
use crate::graphics::effects::EffectsExt;
use crate::graphics::shapes::Shape;
use crate::layout::modifiers::ViewExt;
use crate::stacks::ZStack;
use crate::styles::theme::{ThemeColor, TintKey};
use crate::view::{IntoView, View};
use elg_geometry::Rect;
use elg_paint::{Color, ShapeStyle};
use elg_platform::{Key, PointerButton, PointerSource};
use std::rc::Rc;

/// Validated slider range: a finite minimum, a finite maximum strictly above it, and a non-negative
/// step (`0.0` for continuous).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SliderRange {
    pub(crate) min: f32,
    pub(crate) max: f32,
    pub(crate) step: f32,
}

impl SliderRange {
    /// Normalizes app-provided `(min, max, step)`. Non-finite minimums become `0.0`; non-finite or
    /// non-increasing maximums become `min + 1.0` (or the next representable float above `min`);
    /// non-positive or non-finite steps become `0.0`.
    pub(crate) fn new(min: f32, max: f32, step: f32) -> Self {
        // Far enough in from the ends of what a float holds that the length of the range is finite.
        let limit = f32::MAX / 4.0;
        let min = if min.is_finite() {
            min.clamp(-limit, limit)
        } else {
            0.0
        };
        let max = if max.is_finite() && max > min {
            max.min(limit)
        } else {
            min + 1.0
        };

        // Where adding 1 changes nothing, the next representable float is the end.
        let max = if max > min { max } else { next_above(min) };
        let step = if step.is_finite() && step > 0.0 {
            step
        } else {
            0.0
        };

        Self { min, max, step }
    }

    /// Position of `value` within `[min, max]`, clamped to `0.0..=1.0`.
    pub(crate) fn fraction(self, value: f32) -> f32 {
        let fraction = (value - self.min) / (self.max - self.min);

        if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        }
    }

    /// Value corresponding to a `0.0..=1.0` fraction along the range.
    pub(crate) fn value_at(self, fraction: f32) -> f32 {
        self.min + fraction * (self.max - self.min)
    }

    /// Snaps `value` to the nearest step from `min` (when `step > 0`) and clamps inside `[min, max]`.
    pub(crate) fn settle(self, value: f32) -> f32 {
        if value.is_nan() {
            return self.min;
        }

        let value = if self.step > 0.0 {
            self.min + ((value - self.min) / self.step).round() * self.step
        } else {
            value
        };

        value.clamp(self.min, self.max)
    }

    /// Arrow-key step: `step`, or one twentieth of the range.
    pub(crate) fn increment(self) -> f32 {
        if self.step > 0.0 {
            self.step
        } else {
            (self.max - self.min) / 20.0
        }
    }

    /// Page Up / Page Down step: one tenth of the range, at least one increment.
    pub(crate) fn page(self) -> f32 {
        self.increment().max((self.max - self.min) / 10.0)
    }

    /// Target value for a slider navigation key from `current`, or `None` for other keys.
    pub(crate) fn key_target(self, current: f32, key: Key) -> Option<f32> {
        let current = if current.is_nan() { self.min } else { current };

        let target = match key {
            Key::Left | Key::Down => current - self.increment(),
            Key::Right | Key::Up => current + self.increment(),
            Key::PageDown => current - self.page(),
            Key::PageUp => current + self.page(),
            Key::Home => self.min,
            Key::End => self.max,
            _ => return None,
        };

        Some(target)
    }
}

/// The smallest finite float strictly above `value`.
fn next_above(value: f32) -> f32 {
    let bits = value.to_bits();

    f32::from_bits(if value >= 0.0 { bits + 1 } else { bits - 1 })
}

/// Horizontal track start coordinate and usable travel length inside `bounds` for `thumb_width`.
pub(crate) fn track_span(bounds: Rect, thumb_width: f32) -> (f32, f32) {
    let start = bounds.x + thumb_width * 0.5;
    let length = (bounds.width - thumb_width).max(1.0);

    (start, length)
}

/// Normalized `0.0..=1.0` fraction corresponding to pointer coordinate `x` within `frame`.
pub(crate) fn fraction_for_x(x: f32, frame: Rect, thumb_width: f32) -> f32 {
    let (start, length) = track_span(frame, thumb_width);
    let fraction = ((x - start) / length).clamp(0.0, 1.0);

    if fraction.is_nan() { 0.0 } else { fraction }
}

/// Callbacks supplied by a concrete slider handler to [`SliderDrag::handle_pointer`].
pub(crate) trait SliderDragHooks<T: Copy> {
    fn enabled(&self) -> bool;
    fn pick_target(&self, x: f32, frame: Rect) -> T;
    fn on_activate(&self, target: T);
    fn on_pressed(&self, target: Option<T>);
    fn on_editing(&self, editing: bool);
    fn write_at(&self, target: T, x: f32, frame: Rect);
}

/// Shared pointer-drag and touch-scroll-deferral state machine for single- and dual-thumb sliders.
pub(crate) struct SliderDrag<T: Copy> {
    dragging: Option<T>,
    touch: AxisDragTracker<T>,
}

impl<T: Copy> Default for SliderDrag<T> {
    fn default() -> Self {
        Self {
            dragging: None,
            touch: AxisDragTracker::default(),
        }
    }
}

impl<T: Copy> SliderDrag<T> {
    fn end_drag(&mut self, hooks: &impl SliderDragHooks<T>) -> bool {
        hooks.on_pressed(None);

        if self.dragging.take().is_some() {
            hooks.on_editing(false);

            return true;
        }

        false
    }

    pub(crate) fn handle_pointer(
        &mut self,
        event: &PointerEvent,
        frame: Rect,
        hooks: &impl SliderDragHooks<T>,
    ) -> EventResult {
        if event.kind == PointerKind::Cancel {
            self.touch.cancel();
            self.end_drag(hooks);

            return EventResult::consumed();
        }

        if event.button != PointerButton::Left {
            return EventResult::NONE;
        }

        match event.kind {
            PointerKind::Down => {
                if !hooks.enabled() {
                    return EventResult {
                        consumed: true,
                        cancellable: true,
                        ..EventResult::NONE
                    };
                }

                let target = hooks.pick_target(event.location.x, frame);

                // On touch, defer mutation until horizontal drag locks or release (tap), so a
                // vertical touch scroll starting over the slider does not jump its value.
                if event.source == PointerSource::Touch {
                    self.touch.begin(event.window_location, target);

                    return EventResult {
                        consumed: true,
                        redraw: false,
                        cancellable: true,
                    };
                }

                // A press while one is already down (e.g. lost release) continues the same drag.
                if self.dragging.replace(target).is_none() {
                    hooks.on_editing(true);
                }

                hooks.on_activate(target);
                hooks.on_pressed(Some(target));
                hooks.write_at(target, event.location.x, frame);

                // Follow the pointer directly so outer gestures cannot steal the drag.
                EventResult {
                    consumed: true,
                    redraw: true,
                    cancellable: false,
                }
            }
            PointerKind::Move => {
                match self
                    .touch
                    .check_move(event.window_location, DragAxis::Horizontal)
                {
                    AxisDragUpdate::Pending => {
                        if !hooks.enabled() {
                            self.touch.cancel();

                            return EventResult::consumed();
                        }

                        return EventResult {
                            consumed: true,
                            redraw: false,
                            cancellable: true,
                        };
                    }
                    AxisDragUpdate::Locked(_, target) => {
                        if !hooks.enabled() {
                            return EventResult::consumed();
                        }

                        self.dragging = Some(target);
                        hooks.on_editing(true);
                        hooks.on_activate(target);
                        hooks.on_pressed(Some(target));
                        hooks.write_at(target, event.location.x, frame);

                        return EventResult {
                            consumed: true,
                            redraw: true,
                            cancellable: false,
                        };
                    }
                    AxisDragUpdate::Idle => {}
                }

                let Some(target) = self.dragging else {
                    return EventResult::NONE;
                };

                if !hooks.enabled() {
                    return EventResult::consumed();
                }

                hooks.write_at(target, event.location.x, frame);

                EventResult {
                    consumed: true,
                    redraw: true,
                    cancellable: false,
                }
            }
            PointerKind::Up => {
                if let Some((_, target)) = self.touch.take_pending() {
                    if hooks.enabled() && contains(frame, event.location) {
                        hooks.on_activate(target);
                        hooks.on_editing(true);
                        hooks.write_at(target, event.location.x, frame);
                        hooks.on_editing(false);
                    }

                    return EventResult {
                        consumed: true,
                        redraw: true,
                        cancellable: false,
                    };
                }

                self.end_drag(hooks);

                EventResult {
                    consumed: true,
                    redraw: true,
                    cancellable: false,
                }
            }
            _ => EventResult::NONE,
        }
    }
}

/// Classic capsule track view shared by [`KnobSliderStyle`](crate::KnobSliderStyle) and
/// [`KnobRangeSliderStyle`](crate::KnobRangeSliderStyle).
pub(crate) fn knob_track(track_color: Option<Prop<Color>>, thickness: f32) -> View {
    let color = track_color.unwrap_or_else(|| ThemeColor::Outline.into_prop());

    Shape::capsule()
        .fill(Prop::from_environment(
            move |environment: &EnvironmentValues| ShapeStyle::Color(color.get(environment)),
        ))
        .into_view()
        .frame_with(move |o| o.height(thickness))
}

/// Classic tinted capsule fill view shared by both knob slider styles.
pub(crate) fn knob_fill(
    fill_color: Option<Prop<Color>>,
    thickness: f32,
    is_enabled: Rc<dyn Fn() -> bool>,
) -> View {
    Shape::capsule()
        .fill(Prop::from_environment(
            move |environment: &EnvironmentValues| {
                let base = match &fill_color {
                    Some(color) => color.get(environment),
                    None => environment.get::<TintKey>(),
                };

                ShapeStyle::Color(if is_enabled() {
                    base
                } else {
                    base.with_opacity(
                        environment.token_opacity("classic.opacity.disabled.slider.fill"),
                    )
                })
            },
        ))
        .into_view()
        .frame_with(move |o| o.height(thickness))
}

/// Classic round slider knob layered with a shadow when enabled and without one when disabled.
pub(crate) fn knob_thumb(
    size: f32,
    is_enabled: Rc<dyn Fn() -> bool>,
    is_pressed: Rc<dyn Fn() -> bool>,
    is_hovered: Rc<dyn Fn() -> bool>,
) -> View {
    let make = |shadow: bool| {
        let (enabled, pressed, hovered) =
            (is_enabled.clone(), is_pressed.clone(), is_hovered.clone());
        let fill = Prop::from_environment(move |environment: &EnvironmentValues| {
            let base = environment.token_colour("classic.color.slider.knob");

            ShapeStyle::Color(if !enabled() {
                environment.color(ThemeColor::SurfaceRaised)
            } else if pressed() {
                base.mix(
                    Color::BLACK,
                    environment.token_opacity("classic.opacity.pressed.slider.knob"),
                )
            } else if hovered() {
                base.mix(
                    environment.get::<TintKey>(),
                    environment.token_opacity("classic.opacity.hover.slider.knob"),
                )
            } else {
                base
            })
        });
        let outline = Prop::from_environment(|environment: &EnvironmentValues| {
            environment
                .color(ThemeColor::Outline)
                .with_opacity(environment.token_opacity("classic.opacity.border.slider_knob"))
        });
        let knob = Shape::circle()
            .fill(fill)
            .into_view()
            .overlay(
                Shape::circle().stroke_border(outline, length_here("classic.border.slider.knob")),
            )
            .frame(size, size);

        if shadow {
            knob.shadow(shadow_here("classic.shadow.slider.knob"))
        } else {
            knob
        }
    };

    let (enabled_a, enabled_b) = (is_enabled.clone(), is_enabled.clone());

    ZStack::new()
        .child(make(true).opacity(Prop::from_fn(move || if enabled_a() { 1.0 } else { 0.0 })))
        .child(make(false).opacity(Prop::from_fn(move || if enabled_b() { 0.0 } else { 1.0 })))
        .into_view()
}

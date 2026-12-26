//! The color picker: a swatch button bound to `Color` that opens a popover with a 2D
//! saturation/value square, hue bar, optional opacity bar, and hex text input.

use crate::accessibility::{AccessRole, AccessibilitySpec, with_accessibility};
use crate::controls::button::{Button, ButtonConfiguration, ButtonExt, ButtonStyle, IntoLabel};
use crate::controls::control::IntoBinding;
use crate::environment::EnvironmentValues;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::Prop;
use crate::events::event_element::DisabledKey;
use crate::events::gestures::{AxisDragTracker, AxisDragUpdate, DragAxis};
use crate::events::handlers::EventExt;
use crate::events::{PointerKind, PointerStyle};
use crate::floating::popover::PopoverExt;
use crate::floating::{FloatingAlignment, FloatingEdge};
use crate::graphics::canvas::canvas;
use crate::graphics::decoration::DecorationExt;
use crate::graphics::effects::EffectsExt;
use crate::graphics::shapes::Shape;
use crate::layout::modifiers::ViewExt;
use crate::stacks::{HStack, Spacer, VStack};
use crate::styles::theme::ThemeColor;
use crate::text::Text;
use crate::text::font::{Font, FontExt, Weight};
use crate::text::text_field::TextField;
use crate::tree::ElementId;
use crate::view::update::ViewSlot;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{CornerRadii, HorizontalAlignment, Rect, VerticalAlignment};
use elg_paint::{Color, LinearGradient, ShapeStyle, Stops, UnitPoint};
use elg_platform::PointerButton;
use elg_reactive::{Binding, State, effect, untrack};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Converts sRGB `(r, g, b)` in `0..=1` to `(hue_0_1, sat_0_1, val_0_1)`.
pub(crate) fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let r = if r.is_finite() {
        r.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let g = if g.is_finite() {
        g.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let b = if b.is_finite() {
        b.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        ((g - b) / delta).rem_euclid(6.0) / 6.0
    } else if (max - g).abs() <= 1e-6 {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    let s = if max <= 1e-6 { 0.0 } else { delta / max };

    (h.clamp(0.0, 1.0), s.clamp(0.0, 1.0), max.clamp(0.0, 1.0))
}

/// Converts `(hue_0_1, sat_0_1, val_0_1)` to sRGB `(r, g, b)` in `0..=1`.
pub(crate) fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let h = if h.is_finite() {
        h.rem_euclid(1.0)
    } else {
        0.0
    };
    let s = if s.is_finite() {
        s.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let c = v * s;
    let h6 = h * 6.0;
    let x = c * (1.0 - (h6 % 2.0 - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = match h6.floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    (
        (r1 + m).clamp(0.0, 1.0),
        (g1 + m).clamp(0.0, 1.0),
        (b1 + m).clamp(0.0, 1.0),
    )
}

fn format_hex(color: Color, include_alpha: bool) -> String {
    let byte = |v: f32| {
        if v.is_finite() {
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            0
        }
    };
    let (r, g, b, a) = (byte(color.r), byte(color.g), byte(color.b), byte(color.a));
    if include_alpha && a < 255 {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

fn parse_hex(input: &str, supports_opacity: bool, fallback_alpha: f32) -> Option<Color> {
    let s = input.trim().trim_start_matches('#');
    match s.len() {
        3 => {
            let r = u8::from_str_radix(&s[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&s[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&s[2..3], 16).ok()? * 17;
            Some(Color::new(
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                if supports_opacity {
                    fallback_alpha
                } else {
                    1.0
                },
            ))
        }
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            Some(Color::new(
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                if supports_opacity {
                    fallback_alpha
                } else {
                    1.0
                },
            ))
        }
        8 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            let a = if supports_opacity {
                f32::from(u8::from_str_radix(&s[6..8], 16).ok()?) / 255.0
            } else {
                1.0
            };
            Some(Color::new(
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                a,
            ))
        }
        _ => None,
    }
}

struct ColorPickerShared {
    color: Cell<Binding<Color>>,
    environment: RefCell<EnvironmentValues>,
    version: State<u64>,
    label_slot: Option<ViewSlot>,
}

/// What a [`ColorPickerStyle`] draws a color picker from.
#[derive(Clone)]
pub struct ColorPickerConfiguration {
    shared: Rc<ColorPickerShared>,
    supports_opacity: bool,
    open: State<bool>,
}

impl ColorPickerConfiguration {
    /// The optional label beside the color swatch.
    pub fn label(&self) -> Option<View> {
        self.shared.label_slot.as_ref().map(ViewSlot::view)
    }

    /// The current color. A tracked read.
    pub fn color(&self) -> Color {
        self.shared.version.get();
        self.shared.color.get().get()
    }

    /// Writes a new color to the binding (clamping alpha to `1.0` when opacity is disabled).
    pub fn set_color(&self, mut color: Color) {
        if !self.supports_opacity {
            color.a = 1.0;
        }
        self.shared.color.get().set(color);
    }

    /// Whether the opacity channel is editable.
    pub fn supports_opacity(&self) -> bool {
        self.supports_opacity
    }

    /// Whether the color picker popover is open. A tracked read.
    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    /// Opens or closes the color picker popover.
    pub fn toggle(&self) {
        if untrack(|| self.is_enabled()) {
            let next = !untrack(|| self.open.get());
            self.open.set(next);
        }
    }

    /// Explicitly sets whether the color picker popover is open (opening is ignored while disabled).
    pub fn set_open(&self, open: bool) {
        if !open || untrack(|| self.is_enabled()) {
            self.open.set(open);
        }
    }

    /// Binding to the popover open state, for attaching custom popovers in external styles.
    pub fn open_binding(&self) -> Binding<bool> {
        self.open.into()
    }

    /// False inside `.disabled(true)`. A tracked read.
    pub fn is_enabled(&self) -> bool {
        self.shared.version.get();

        let environment = self.shared.environment.borrow().clone();

        !environment.get::<DisabledKey>()
    }
}

/// How a color picker looks.
pub trait ColorPickerStyle: 'static {
    fn make_body(&self, picker: ColorPickerConfiguration) -> View;
}

crate::environment::define_style_key! {
    any = AnyColorPickerStyle,
    key = ColorPickerStyleKey,
    trait = ColorPickerStyle,
    name = "elg.color_picker_style",
    default = DefaultColorPickerStyle,
    any_doc = "A style of color pickers as the environment holds it.",
    key_doc = "The style of the color pickers below, which is read when a color picker is made.",
}

/// The style of the color pickers inside a view.
#[crate::dot_helpers]
pub trait ColorPickerExt: IntoView + Sized {
    fn color_picker_style(self, style: impl ColorPickerStyle) -> View {
        self.environment::<ColorPickerStyleKey>(AnyColorPickerStyle::new(style))
    }
}

impl<V: IntoView> ColorPickerExt for V {}

/// A core color value picker bound to `Color`.
pub struct ColorPicker {
    label: Option<View>,
    color: Binding<Color>,
    supports_opacity: bool,
}

#[crate::dot_helpers]
impl ColorPicker {
    pub fn new(label: impl IntoLabel, color: impl IntoBinding<Color>) -> Self {
        Self {
            label: Some(label.into_label()),
            color: color.into_binding(),
            supports_opacity: true,
        }
    }

    pub fn unlabeled(color: impl IntoBinding<Color>) -> Self {
        Self {
            label: None,
            color: color.into_binding(),
            supports_opacity: true,
        }
    }

    /// Whether the user can adjust the alpha channel (default `true`).
    pub fn supports_opacity(mut self, supports: bool) -> Self {
        self.supports_opacity = supports;

        self
    }
}

impl IntoView for ColorPicker {
    fn into_view(self) -> View {
        let color = self.color;
        let supports_opacity = self.supports_opacity;
        let node = View::new(ColorPickerNode {
            label: self.label,
            color,
            supports_opacity,
        });

        with_accessibility(
            node,
            AccessibilitySpec {
                role: Some(AccessRole::Button),
                value: Some(Prop::from_fn(move || {
                    format_hex(color.get(), supports_opacity)
                })),
                ..AccessibilitySpec::default()
            },
        )
    }
}

struct ColorPickerNode {
    label: Option<View>,
    color: Binding<Color>,
    supports_opacity: bool,
}

impl ViewNode for ColorPickerNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let environment = context.environment().clone();
        let style = untrack(|| environment.get::<ColorPickerStyleKey>());
        let open = State::new(false);
        let shared = Rc::new(ColorPickerShared {
            color: Cell::new(self.color),
            environment: RefCell::new(environment),
            version: State::new(0),
            label_slot: self
                .label
                .as_ref()
                .map(|label| ViewSlot::new(label.clone())),
        });

        let config = ColorPickerConfiguration {
            shared: shared.clone(),
            supports_opacity: self.supports_opacity,
            open,
        };

        let id = style.0.make_body(config).lower(context);

        context
            .tree()
            .keep_binding(id, "color_picker_shared", shared);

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
            .and_then(|old| old.downcast_ref::<ColorPickerNode>())
        else {
            return false;
        };

        if self.label.is_some() != old.label.is_some()
            || self.supports_opacity != old.supports_opacity
        {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "color_picker_shared")
            .and_then(|entry| entry.downcast::<ColorPickerShared>().ok())
        else {
            return false;
        };

        shared.color.set(self.color);
        *shared.environment.borrow_mut() = context.environment().clone();

        if let (Some(slot), Some(label)) = (&shared.label_slot, &self.label) {
            slot.update(label);
        }

        shared.version.set(shared.version.peek() + 1);

        true
    }
}

fn draw_checkerboard(
    ctx: &mut crate::graphics::canvas::GraphicsContext,
    width: f32,
    height: f32,
    cell: f32,
) {
    let light = Color::rgb(0.84, 0.84, 0.86);
    let dark = Color::rgb(0.62, 0.62, 0.65);
    ctx.fill_rect(Rect::new(0.0, 0.0, width, height), light);

    let cols = (width / cell).ceil() as i32;
    let rows = (height / cell).ceil() as i32;
    for r in 0..rows {
        for c in 0..cols {
            if (r + c) % 2 == 1 {
                ctx.fill_rect(
                    Rect::new(c as f32 * cell, r as f32 * cell, cell, cell),
                    dark,
                );
            }
        }
    }
}

struct SwatchButtonStyle;

impl ButtonStyle for SwatchButtonStyle {
    fn make_body(&self, button: ButtonConfiguration) -> View {
        let state = button.clone();
        let cursor = Prop::from_fn(move || {
            if state.is_enabled() {
                PointerStyle::Pointer
            } else {
                PointerStyle::Automatic
            }
        });

        button.label().pointer_style(cursor)
    }
}

/// Defers building the color picker popover's reactive states and effects until `lower`, so they
/// always run inside the owning `Scope` (both in in-window overlays and native popup windows).
struct ColorPopoverNode {
    picker: ColorPickerConfiguration,
}

impl ViewNode for ColorPopoverNode {
    fn lower(&self, context: &LowerContext) -> ElementId {
        color_popover_body(self.picker.clone()).lower(context)
    }
}

fn color_popover_body(picker: ColorPickerConfiguration) -> View {
    const SV_W: f32 = 220.0;
    const SV_H: f32 = 150.0;
    const BAR_H: f32 = 14.0;

    let initial = untrack(|| picker.color());
    let (h0, s0, v0) = rgb_to_hsv(initial.r, initial.g, initial.b);
    let hue = State::new(h0);
    let sat = State::new(s0);
    let val = State::new(v0);
    let alpha = State::new(if picker.supports_opacity() {
        initial.a.clamp(0.0, 1.0)
    } else {
        1.0
    });
    let hex_text = State::new(format_hex(initial, picker.supports_opacity()));
    let syncing_hex = State::new(false);

    // Keep HSV + hex synchronized if the external Color binding changes.
    {
        let picker = picker.clone();
        let last_color = Cell::new(initial);
        effect(move || {
            let c = picker.color();
            let prev = last_color.replace(c);
            if color_bits(prev) == color_bits(c) {
                return;
            }
            let (hr, hg, hb) = hsv_to_rgb(
                untrack(|| hue.get()),
                untrack(|| sat.get()),
                untrack(|| val.get()),
            );
            let rgb_changed =
                (hr - c.r).abs() > 1e-3 || (hg - c.g).abs() > 1e-3 || (hb - c.b).abs() > 1e-3;
            if rgb_changed {
                let (h, s, v) = rgb_to_hsv(c.r, c.g, c.b);
                if s > 1e-4 && v > 1e-4 {
                    hue.set(h);
                }
                sat.set(s);
                val.set(v);
            }
            let next_a = if picker.supports_opacity() {
                c.a.clamp(0.0, 1.0)
            } else {
                1.0
            };
            if (untrack(|| alpha.get()) - next_a).abs() > 1e-3 {
                alpha.set(next_a);
            }
            let formatted = format_hex(c, picker.supports_opacity());
            if untrack(|| hex_text.get()) != formatted {
                syncing_hex.set(true);
                hex_text.set(formatted);
            }
        });
    }

    let push_hsv = {
        let picker = picker.clone();
        Rc::new(move || {
            let (r, g, b) = hsv_to_rgb(
                untrack(|| hue.get()),
                untrack(|| sat.get()),
                untrack(|| val.get()),
            );
            let a = if picker.supports_opacity() {
                untrack(|| alpha.get())
            } else {
                1.0
            };
            picker.set_color(Color::new(r, g, b, a));
        })
    };

    // 2D Saturation/Value square.
    let sv_dragging = State::new(false);
    let push_sv = push_hsv.clone();
    let sv_square = canvas(move |ctx| {
        let h = hue.get();
        let s = sat.get();
        let v = val.get();
        let (pr, pg, pb) = hsv_to_rgb(h, 1.0, 1.0);
        let pure = Color::rgb(pr, pg, pb);
        let area = Rect::new(0.0, 0.0, SV_W, SV_H);

        ctx.draw_rect(
            area,
            CornerRadii::default(),
            ShapeStyle::Linear(LinearGradient {
                stops: Stops::evenly(&[Color::WHITE, pure]),
                start: UnitPoint::LEADING,
                end: UnitPoint::TRAILING,
            }),
            Color::CLEAR,
            0.0,
        );
        ctx.draw_rect(
            area,
            CornerRadii::default(),
            ShapeStyle::Linear(LinearGradient {
                stops: Stops::evenly(&[Color::CLEAR, Color::BLACK]),
                start: UnitPoint::TOP,
                end: UnitPoint::BOTTOM,
            }),
            Color::CLEAR,
            0.0,
        );

        let cx = s * SV_W;
        let cy = (1.0 - v) * SV_H;
        ctx.stroke_rounded_rect(
            Rect::new(cx - 6.0, cy - 6.0, 12.0, 12.0),
            CornerRadii::all(6.0),
            Color::WHITE,
            2.0,
        );
        ctx.stroke_rounded_rect(
            Rect::new(cx - 7.0, cy - 7.0, 14.0, 14.0),
            CornerRadii::all(7.0),
            Color::new(0.0, 0.0, 0.0, 0.65),
            1.0,
        );
    })
    .frame(SV_W, SV_H)
    .clip_shape(Shape::rounded_rectangle(6.0))
    .on_pointer(move |event| {
        if event.button != PointerButton::Left && event.kind != PointerKind::Move {
            return false;
        }
        match event.kind {
            PointerKind::Down => {
                sv_dragging.set(true);
                sat.set((event.location.x / SV_W).clamp(0.0, 1.0));
                val.set((1.0 - event.location.y / SV_H).clamp(0.0, 1.0));
                push_sv();
                true
            }
            PointerKind::Move if untrack(|| sv_dragging.get()) => {
                sat.set((event.location.x / SV_W).clamp(0.0, 1.0));
                val.set((1.0 - event.location.y / SV_H).clamp(0.0, 1.0));
                push_sv();
                true
            }
            PointerKind::Up | PointerKind::Cancel if untrack(|| sv_dragging.get()) => {
                sv_dragging.set(false);
                true
            }
            _ => false,
        }
    });

    let hue_bar = color_slider_bar(SV_W, BAR_H, hue, 0.9999, push_hsv.clone(), move |ctx| {
        ctx.draw_rect(
            Rect::new(0.0, 0.0, SV_W, BAR_H),
            CornerRadii::default(),
            ShapeStyle::Linear(LinearGradient {
                stops: Stops::evenly(&[
                    Color::rgb(1.0, 0.0, 0.0),
                    Color::rgb(1.0, 1.0, 0.0),
                    Color::rgb(0.0, 1.0, 0.0),
                    Color::rgb(0.0, 1.0, 1.0),
                    Color::rgb(0.0, 0.0, 1.0),
                    Color::rgb(1.0, 0.0, 1.0),
                    Color::rgb(1.0, 0.0, 0.0),
                ]),
                start: UnitPoint::LEADING,
                end: UnitPoint::TRAILING,
            }),
            Color::CLEAR,
            0.0,
        );
    });

    let mut column = VStack::new()
        .alignment(HorizontalAlignment::Leading)
        .spacing(10.0)
        .child(sv_square)
        .child(hue_bar);

    if picker.supports_opacity() {
        let alpha_bar = color_slider_bar(SV_W, BAR_H, alpha, 1.0, push_hsv, move |ctx| {
            let (r, g, b) = hsv_to_rgb(hue.get(), sat.get(), val.get());
            draw_checkerboard(ctx, SV_W, BAR_H, 5.0);
            ctx.draw_rect(
                Rect::new(0.0, 0.0, SV_W, BAR_H),
                CornerRadii::default(),
                ShapeStyle::Linear(LinearGradient {
                    stops: Stops::evenly(&[Color::new(r, g, b, 0.0), Color::new(r, g, b, 1.0)]),
                    start: UnitPoint::LEADING,
                    end: UnitPoint::TRAILING,
                }),
                Color::CLEAR,
                0.0,
            );
        });

        column = column.child(alpha_bar);
    }

    // Hex text input synced with the color.
    let picker_hex = picker.clone();
    let supports_opacity = picker.supports_opacity();
    let hex_field = TextField::new("#RRGGBB", hex_text)
        .on_submit(move || {
            let text = untrack(|| hex_text.get());
            if let Some(parsed) = parse_hex(&text, supports_opacity, untrack(|| alpha.get())) {
                picker_hex.set_color(parsed);
            } else {
                syncing_hex.set(true);
                hex_text.set(format_hex(untrack(|| picker_hex.color()), supports_opacity));
            }
        })
        .into_view();

    {
        let picker_live = picker;
        effect(move || {
            let text = hex_text.get();
            if untrack(|| syncing_hex.get()) {
                syncing_hex.set(false);
                return;
            }
            if let Some(parsed) = parse_hex(&text, supports_opacity, untrack(|| alpha.get())) {
                picker_live.set_color(parsed);
            }
        });
    }

    let hex_row = HStack::new()
        .alignment(VerticalAlignment::Center)
        .spacing(8.0)
        .child(
            Text::new("Hex")
                .into_view()
                .font(Font::platform(12.0, Weight::Medium))
                .foreground_style(ThemeColor::Secondary),
        )
        .child(hex_field)
        .into_view()
        .frame(SV_W, 28.0);

    column.child(hex_row).into_view()
}

fn color_bits(color: Color) -> (u32, u32, u32, u32) {
    (
        color.r.to_bits(),
        color.g.to_bits(),
        color.b.to_bits(),
        color.a.to_bits(),
    )
}

/// Shared horizontal capsule slider bar for the color picker's hue and opacity channels.
fn color_slider_bar(
    width: f32,
    height: f32,
    value: State<f32>,
    max_value: f32,
    on_change: Rc<dyn Fn()>,
    paint_track: impl Fn(&mut crate::graphics::canvas::GraphicsContext) + 'static,
) -> View {
    let dragging = State::new(false);
    let mut touch = AxisDragTracker::default();

    canvas(move |ctx| {
        paint_track(ctx);
        let cx = value.get() * width;
        ctx.stroke_rounded_rect(
            Rect::new((cx - 4.0).clamp(1.0, width - 9.0), 1.0, 8.0, height - 2.0),
            CornerRadii::all(4.0),
            Color::WHITE,
            2.0,
        );
    })
    .frame(width, height)
    .clip_shape(Shape::capsule())
    .on_pointer(move |event| {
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
                value.set((event.location.x / width).clamp(0.0, max_value));
                on_change();
                true
            }
            PointerKind::Move => {
                match touch.check_move(event.window_location, DragAxis::Horizontal) {
                    AxisDragUpdate::Pending => return true,
                    AxisDragUpdate::Locked(_, ()) => dragging.set(true),
                    AxisDragUpdate::Idle => {}
                }
                if !untrack(|| dragging.get()) {
                    return false;
                }
                value.set((event.location.x / width).clamp(0.0, max_value));
                on_change();
                true
            }
            PointerKind::Up => {
                if touch.take_pending().is_some() {
                    value.set((event.location.x / width).clamp(0.0, max_value));
                    on_change();
                    return true;
                }
                if untrack(|| dragging.get()) {
                    dragging.set(false);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    })
}

/// The default color picker look: an optional label beside a rounded color swatch that opens a
/// popover with SV square, hue/opacity sliders, and hex entry.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultColorPickerStyle;

impl ColorPickerStyle for DefaultColorPickerStyle {
    fn make_body(&self, picker: ColorPickerConfiguration) -> View {
        let swatch_picker = picker.clone();
        let swatch_visual = canvas(move |ctx| {
            draw_checkerboard(ctx, 28.0, 20.0, 5.0);
            ctx.fill_rect(Rect::new(0.0, 0.0, 28.0, 20.0), swatch_picker.color());
        })
        .frame(28.0, 20.0)
        .clip_shape(Shape::rounded_rectangle(5.0))
        .overlay(Shape::rounded_rectangle(5.0).stroke_border(ThemeColor::Outline, 1.0));

        let toggle_picker = picker.clone();
        let pop_picker = picker.clone();
        let swatch_button = Button::new(swatch_visual, move || toggle_picker.toggle())
            .into_view()
            .button_style(SwatchButtonStyle)
            .popover_with(
                picker.open_binding(),
                move || {
                    View::new(ColorPopoverNode {
                        picker: pop_picker.clone(),
                    })
                },
                |options| {
                    options
                        .edge(FloatingEdge::Bottom)
                        .alignment(FloatingAlignment::End)
                        .spacing(6.0)
                },
            );

        match picker.label() {
            Some(label) => {
                let state = picker.clone();
                let color = crate::controls::control::enabled_foreground(Rc::new(move || {
                    state.is_enabled()
                }));

                HStack::new()
                    .alignment(VerticalAlignment::Center)
                    .spacing(12.0)
                    .child(label.foreground_style(color))
                    .child(Spacer::new())
                    .child(swatch_button)
                    .into_view()
            }
            None => swatch_button,
        }
    }
}

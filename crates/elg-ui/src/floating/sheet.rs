//! Modal sheets: window-modal panels centered over a dimmed scrim inside the window's floating
//! layer, with Escape and optional scrim-click dismissal.

use crate::accessibility::{AccessRole, AccessibilitySpec, with_accessibility};
use crate::controls::control::IntoBinding;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{Environment, EnvironmentValues};
use crate::events::PointerKind;
use crate::events::handlers::EventExt;
use crate::floating::floating_view::{FloatingKind, floating_view};
use crate::floating::popover::panel_shadow;
use crate::floating::{
    FloatingBoundary, FloatingDismiss, FloatingOptions, FloatingPlacement, PopupMotion,
};
use crate::graphics::decoration::DecorationExt;
use crate::graphics::effects::EffectsExt;
use crate::graphics::shapes::{Rectangle, Shape, ShapeExt};
use crate::layout::modifiers::{FlexibleFrameOptions, ViewExt};
use crate::stacks::ZStack;
use crate::styles::theme::ThemeColor;
use crate::view::{IntoView, View};
use elg_animation::{Animation, Transition};
use elg_geometry::Alignment;
use elg_paint::Color;
use elg_reactive::untrack;
use std::rc::Rc;

/// Options controlling how a modal sheet behaves and looks.
#[derive(Clone)]
pub struct SheetOptions {
    /// Whether clicking the dimmed backdrop outside the sheet closes it (default `true`).
    pub dismiss_on_scrim: bool,
    /// Whether pressing Escape closes the sheet (default `true`).
    pub dismiss_on_escape: bool,
    /// Whether the default style adds inner padding around the sheet's content (default `true`).
    pub padded: Prop<bool>,
    /// Override color for the backdrop scrim, or `None` for the style default.
    pub scrim: Option<Color>,
    /// Enter/exit motion; unset uses the style's default, and `PopupMotion::none()` disables it.
    pub motion: Option<PopupMotion>,
}

impl Default for SheetOptions {
    fn default() -> Self {
        Self {
            dismiss_on_scrim: true,
            dismiss_on_escape: true,
            padded: true.into_prop(),
            scrim: None,
            motion: None,
        }
    }
}

#[crate::dot_helpers]
impl SheetOptions {
    /// Whether clicking the dimmed backdrop closes the sheet.
    pub fn dismiss_on_scrim(mut self, dismiss: bool) -> Self {
        self.dismiss_on_scrim = dismiss;

        self
    }

    /// Whether pressing Escape closes the sheet.
    pub fn dismiss_on_escape(mut self, dismiss: bool) -> Self {
        self.dismiss_on_escape = dismiss;

        self
    }

    /// Whether the sheet style pads its content.
    pub fn padded(mut self, padded: impl IntoProp<bool>) -> Self {
        self.padded = padded.into_prop();

        self
    }

    /// Sets a custom backdrop scrim color.
    pub fn scrim(mut self, color: impl Into<Color>) -> Self {
        self.scrim = Some(color.into());

        self
    }

    /// Sets the sheet's enter/exit motion.
    pub fn motion(mut self, motion: PopupMotion) -> Self {
        self.motion = Some(motion);

        self
    }
}

/// What a [`SheetStyle`] draws a sheet from.
#[derive(Clone)]
pub struct SheetConfiguration {
    content: View,
    padded: Prop<bool>,
    dismiss_on_scrim: bool,
    scrim: Option<Color>,
    dismiss: Rc<dyn Fn()>,
    environment: EnvironmentValues,
}

impl SheetConfiguration {
    /// The content presented inside the sheet.
    pub fn content(&self) -> View {
        self.content.clone()
    }

    /// Whether the sheet wants standard inner padding. A tracked read.
    pub fn is_padded(&self) -> bool {
        self.padded.get(&self.environment)
    }

    /// Whether clicking outside the sheet card should dismiss it.
    pub fn dismiss_on_scrim(&self) -> bool {
        self.dismiss_on_scrim
    }

    /// Optional caller-provided scrim color override.
    pub fn scrim(&self) -> Option<Color> {
        self.scrim
    }

    /// Dismisses the sheet by setting its presentation binding to `false`.
    pub fn dismiss(&self) {
        (self.dismiss)();
    }
}

/// How a modal sheet is styled (scrim + dialog container).
pub trait SheetStyle: 'static {
    fn make_body(&self, sheet: SheetConfiguration) -> View;

    /// Default enter/exit motion for sheets using this style.
    fn motion(&self) -> Option<PopupMotion> {
        Some(PopupMotion::new(
            Transition::opacity(),
            Animation::smooth(0.18),
        ))
    }
}

crate::environment::define_style_key! {
    any = AnySheetStyle,
    key = SheetStyleKey,
    trait = SheetStyle,
    name = "elg.sheet_style",
    default = DefaultSheetStyle,
    any_doc = "A style of sheets as the environment holds it.",
    key_doc = "The style of the sheets below.",
}

/// Builds a full-window modal scrim + centered card layout.
pub(crate) fn modal_scrim_layout(
    card: View,
    scrim_color: Color,
    dismiss_on_scrim: bool,
    dismiss: Rc<dyn Fn()>,
) -> View {
    let scrim = Rectangle
        .fill(scrim_color)
        .frame_flexible(
            FlexibleFrameOptions::default()
                .max_width(f32::INFINITY)
                .max_height(f32::INFINITY),
        )
        .on_pointer(move |event| {
            if event.kind == PointerKind::Down && dismiss_on_scrim {
                dismiss();
            }
            true
        });

    let card = card.on_pointer(|_| true);

    let overlay = ZStack::new()
        .alignment(Alignment::CENTER)
        .child(scrim)
        .child(card.padding(24.0))
        .into_view()
        .frame_flexible(
            FlexibleFrameOptions::default()
                .max_width(f32::INFINITY)
                .max_height(f32::INFINITY),
        );

    with_accessibility(
        overlay,
        AccessibilitySpec {
            role: Some(AccessRole::Group),
            ..AccessibilitySpec::default()
        },
    )
}

/// The default modal sheet look: a dimmed backdrop scrim with a centered raised surface card,
/// rounded corners, hairline border, and drop shadow.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultSheetStyle;

impl SheetStyle for DefaultSheetStyle {
    fn make_body(&self, sheet: SheetConfiguration) -> View {
        let padded = sheet.clone();
        let shape = Shape::rounded_rectangle(12.0);
        let card = sheet
            .content()
            .padding(Prop::from_fn(
                move || {
                    if padded.is_padded() { 20.0 } else { 0.0 }
                },
            ))
            .clip_shape(shape.clone())
            .background_in(ThemeColor::Surface, shape.clone())
            .overlay(shape.stroke_border(ThemeColor::Outline, 1.0))
            .shadow(panel_shadow(20.0));

        let scrim = sheet.scrim().unwrap_or(Color::new(0.0, 0.0, 0.0, 0.45));
        let dismiss_fn = {
            let sheet = sheet.clone();
            Rc::new(move || sheet.dismiss())
        };

        modal_scrim_layout(card, scrim, sheet.dismiss_on_scrim(), dismiss_fn)
    }
}

/// Just the dimmed scrim and the content without a surrounding card box.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainSheetStyle;

impl SheetStyle for PlainSheetStyle {
    fn make_body(&self, sheet: SheetConfiguration) -> View {
        let scrim = sheet.scrim().unwrap_or(Color::new(0.0, 0.0, 0.0, 0.45));
        let dismiss_fn = {
            let sheet = sheet.clone();
            Rc::new(move || sheet.dismiss())
        };

        modal_scrim_layout(sheet.content(), scrim, sheet.dismiss_on_scrim(), dismiss_fn)
    }
}

/// Window-modal sheets presented over a view, and the style of sheets inside it.
#[crate::dot_helpers]
pub trait SheetExt: IntoView + Sized {
    /// Presents `content` as a window-modal sheet while `is_presented` is true.
    fn sheet<V: IntoView>(
        self,
        is_presented: impl IntoBinding<bool>,
        content: impl Fn() -> V + 'static,
    ) -> View {
        self.sheet_with(is_presented, content, |options| options)
    }

    /// Presents `content` as a window-modal sheet with customized [`SheetOptions`].
    fn sheet_with<V: IntoView>(
        self,
        is_presented: impl IntoBinding<bool>,
        content: impl Fn() -> V + 'static,
        options: impl FnOnce(SheetOptions) -> SheetOptions,
    ) -> View {
        let options = options(SheetOptions::default());
        let binding = is_presented.into_binding();
        let padded = options.padded;
        let dismiss_on_scrim = options.dismiss_on_scrim;
        let scrim = options.scrim;

        let panel = move |environment: &EnvironmentValues| {
            let style = untrack(|| Environment::<SheetStyleKey>::new().get());
            let dismiss: Rc<dyn Fn()> = Rc::new(move || binding.set(false));

            style.0.make_body(SheetConfiguration {
                content: content().into_view(),
                padded: padded.clone(),
                dismiss_on_scrim,
                scrim,
                dismiss,
                environment: environment.clone(),
            })
        };

        floating_view(
            self.into_view(),
            binding,
            Rc::new(panel),
            FloatingOptions {
                placement: FloatingPlacement::default(),
                boundary: FloatingBoundary::Window,
                dismiss: FloatingDismiss {
                    outside_click: false,
                    escape: options.dismiss_on_escape,
                    // It is for the window, wherever the view that shows it went.
                    out_of_sight: false,
                },
                motion: options.motion,
            },
            FloatingKind {
                style_motion: Some(|environment| environment.get::<SheetStyleKey>().0.motion()),
                full_window: true,
                ..FloatingKind::default()
            },
        )
    }

    /// Sets the style of sheets presented within this view.
    fn sheet_style(self, style: impl SheetStyle) -> View {
        self.environment::<SheetStyleKey>(AnySheetStyle::new(style))
    }
}

impl<V: IntoView> SheetExt for V {}

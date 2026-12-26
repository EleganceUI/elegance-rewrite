//! Modal alerts: window-modal confirmation and notice dialogs with a title, optional message,
//! and semantic actions (default, cancel, destructive).

use crate::controls::button::{BorderedButtonStyle, Button, ButtonExt, ProminentButtonStyle};
use crate::controls::control::IntoBinding;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{Environment, EnvironmentValues};
use crate::events::callback;
use crate::floating::floating_view::{FloatingKind, floating_view};
use crate::floating::popover::panel_shadow;
use crate::floating::sheet::modal_scrim_layout;
use crate::floating::{
    FloatingBoundary, FloatingDismiss, FloatingOptions, FloatingPlacement, PopupMotion,
};
use crate::graphics::decoration::DecorationExt;
use crate::graphics::effects::EffectsExt;
use crate::graphics::shapes::Shape;
use crate::layout::modifiers::{FlexibleFrameOptions, ViewExt};
use crate::stacks::{HStack, Spacer, VStack};
use crate::styles::theme::{ThemeColor, TintExt};
use crate::text::Text;
use crate::text::font::{Font, FontExt, Weight};
use crate::view::{IntoView, View};
use elg_animation::{Animation, Transition};
use elg_geometry::{EdgeInsets, HorizontalAlignment, VerticalAlignment};
use elg_paint::Color;
use elg_reactive::untrack;
use std::rc::Rc;

/// The semantic role of an [`AlertAction`] button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlertRole {
    #[default]
    Default,
    Cancel,
    Destructive,
}

/// One action button shown at the bottom of an alert dialog.
#[derive(Clone)]
pub struct AlertAction {
    label: String,
    role: AlertRole,
    action: Rc<dyn Fn()>,
}

impl AlertAction {
    /// A standard primary action button.
    pub fn new(label: impl Into<String>, action: impl FnMut() + 'static) -> Self {
        Self {
            label: label.into(),
            role: AlertRole::Default,
            action: callback::action(action),
        }
    }

    /// A cancel button that simply dismisses the alert.
    pub fn cancel(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            role: AlertRole::Cancel,
            action: Rc::new(|| {}),
        }
    }

    /// A cancel button that runs `action` when chosen.
    pub fn cancel_with(label: impl Into<String>, action: impl FnMut() + 'static) -> Self {
        Self {
            label: label.into(),
            role: AlertRole::Cancel,
            action: callback::action(action),
        }
    }

    /// A destructive action button (styled with a danger/red accent by default).
    pub fn destructive(label: impl Into<String>, action: impl FnMut() + 'static) -> Self {
        Self {
            label: label.into(),
            role: AlertRole::Destructive,
            action: callback::action(action),
        }
    }

    /// The button's label text.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The button's semantic role.
    pub fn role(&self) -> AlertRole {
        self.role
    }

    /// Runs the button's callback.
    pub fn run(&self) {
        (self.action)();
    }
}

/// Options for configuring an alert presented via [`AlertExt::alert_with`].
#[derive(Clone)]
pub struct AlertOptions {
    /// Optional explanatory body text shown below the title.
    pub message: Option<Prop<String>>,
    /// The action buttons; when empty, a default "OK" button is added automatically.
    pub actions: Vec<AlertAction>,
    /// Whether pressing Escape dismisses the alert (default `true`).
    pub dismiss_on_escape: bool,
    /// Optional custom scrim color.
    pub scrim: Option<Color>,
    /// Enter/exit motion; unset uses the style default.
    pub motion: Option<PopupMotion>,
}

impl Default for AlertOptions {
    fn default() -> Self {
        Self {
            message: None,
            actions: Vec::new(),
            dismiss_on_escape: true,
            scrim: None,
            motion: None,
        }
    }
}

#[crate::dot_helpers]
impl AlertOptions {
    /// Sets the explanatory message shown beneath the alert title.
    pub fn message(mut self, message: impl IntoProp<String>) -> Self {
        self.message = Some(message.into_prop());

        self
    }

    /// Adds an action button to the alert.
    pub fn action(mut self, action: AlertAction) -> Self {
        self.actions.push(action);

        self
    }

    /// Replaces the alert's action buttons.
    pub fn actions(mut self, actions: impl IntoIterator<Item = AlertAction>) -> Self {
        self.actions = actions.into_iter().collect();

        self
    }

    /// Whether pressing Escape dismisses the alert.
    pub fn dismiss_on_escape(mut self, dismiss: bool) -> Self {
        self.dismiss_on_escape = dismiss;

        self
    }

    /// Sets a custom backdrop scrim color.
    pub fn scrim(mut self, color: impl Into<Color>) -> Self {
        self.scrim = Some(color.into());

        self
    }

    /// Sets the alert's enter/exit motion.
    pub fn motion(mut self, motion: PopupMotion) -> Self {
        self.motion = Some(motion);

        self
    }
}

/// What an [`AlertStyle`] draws an alert dialog from.
#[derive(Clone)]
pub struct AlertConfiguration {
    title: Prop<String>,
    message: Option<Prop<String>>,
    actions: Vec<AlertAction>,
    scrim: Option<Color>,
    dismiss: Rc<dyn Fn()>,
}

impl AlertConfiguration {
    /// The dialog's heading text.
    pub fn title(&self) -> Prop<String> {
        self.title.clone()
    }

    /// Optional body message text.
    pub fn message(&self) -> Option<Prop<String>> {
        self.message.clone()
    }

    /// The action buttons (guaranteed non-empty; defaults to a single "OK" action).
    pub fn actions(&self) -> &[AlertAction] {
        &self.actions
    }

    /// Optional custom scrim color.
    pub fn scrim(&self) -> Option<Color> {
        self.scrim
    }

    /// Dismisses the alert by setting its presentation binding to `false`.
    pub fn dismiss(&self) {
        (self.dismiss)();
    }
}

/// How an alert dialog looks.
pub trait AlertStyle: 'static {
    fn make_body(&self, alert: AlertConfiguration) -> View;

    fn motion(&self) -> Option<PopupMotion> {
        Some(PopupMotion::new(
            Transition::opacity(),
            Animation::smooth(0.16),
        ))
    }
}

crate::environment::define_style_key! {
    any = AnyAlertStyle,
    key = AlertStyleKey,
    trait = AlertStyle,
    name = "elg.alert_style",
    default = DefaultAlertStyle,
    any_doc = "A style of alerts as the environment holds it.",
    key_doc = "The style of the alerts below.",
}

/// The default alert look: a centered surface card with bold title, secondary message, and
/// trailing action buttons styled by role.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultAlertStyle;

impl AlertStyle for DefaultAlertStyle {
    fn make_body(&self, alert: AlertConfiguration) -> View {
        let mut column = VStack::new()
            .alignment(HorizontalAlignment::Leading)
            .spacing(10.0)
            .child(
                Text::new(alert.title())
                    .into_view()
                    .font(Font::platform(16.0, Weight::Semibold))
                    .foreground_style(ThemeColor::Primary),
            );

        if let Some(message) = alert.message() {
            column = column.child(
                Text::new(message)
                    .into_view()
                    .font(Font::platform(13.0, Weight::Regular))
                    .foreground_style(ThemeColor::Secondary),
            );
        }

        let buttons: Vec<View> = alert
            .actions()
            .iter()
            .cloned()
            .map(|action| {
                let dismiss = alert.clone();
                let label = action.label().to_string();
                let role = action.role();
                let button = Button::new(label, move || {
                    dismiss.dismiss();
                    action.run();
                });

                match role {
                    AlertRole::Default => button.into_view().button_style(ProminentButtonStyle),
                    AlertRole::Cancel => button.into_view().button_style(BorderedButtonStyle),
                    AlertRole::Destructive => button
                        .into_view()
                        .button_style(ProminentButtonStyle)
                        .tint(Color::rgb(0.86, 0.22, 0.22)),
                }
            })
            .collect();

        let action_row = HStack::new()
            .alignment(VerticalAlignment::Center)
            .spacing(8.0)
            .child(Spacer::new())
            .children(buttons)
            .into_view()
            .padding_insets(EdgeInsets {
                top: 8.0,
                ..EdgeInsets::default()
            });

        let shape = Shape::rounded_rectangle(12.0);
        let card = column
            .child(action_row)
            .into_view()
            .padding(20.0)
            .frame_flexible(
                FlexibleFrameOptions::default()
                    .min_width(300.0)
                    .max_width(420.0),
            )
            .clip_shape(shape.clone())
            .background_in(ThemeColor::Surface, shape.clone())
            .overlay(shape.stroke_border(ThemeColor::Outline, 1.0))
            .shadow(panel_shadow(22.0));

        let scrim = alert.scrim().unwrap_or(Color::new(0.0, 0.0, 0.0, 0.48));
        let dismiss_fn = {
            let alert = alert.clone();
            Rc::new(move || alert.dismiss())
        };

        // Alerts require an explicit button choice (or Escape); clicking the scrim does not dismiss.
        modal_scrim_layout(card, scrim, false, dismiss_fn)
    }
}

/// Modal alert dialogs presented over a view, and the style of alerts inside it.
#[crate::dot_helpers]
pub trait AlertExt: IntoView + Sized {
    /// Presents a modal alert with `title`, `message`, and `actions` while `is_presented` is true.
    fn alert(
        self,
        is_presented: impl IntoBinding<bool>,
        title: impl IntoProp<String>,
        message: impl IntoProp<String>,
        actions: impl IntoIterator<Item = AlertAction>,
    ) -> View {
        let actions: Vec<AlertAction> = actions.into_iter().collect();
        self.alert_with(is_presented, title, |options| {
            options.message(message).actions(actions)
        })
    }

    /// Presents a modal alert with customized [`AlertOptions`].
    fn alert_with(
        self,
        is_presented: impl IntoBinding<bool>,
        title: impl IntoProp<String>,
        options: impl FnOnce(AlertOptions) -> AlertOptions,
    ) -> View {
        let options = options(AlertOptions::default());
        let binding = is_presented.into_binding();
        let title = title.into_prop();
        let message = options.message;
        let scrim = options.scrim;
        let actions = if options.actions.is_empty() {
            vec![AlertAction::cancel("OK")]
        } else {
            options.actions
        };

        let panel = move |_environment: &EnvironmentValues| {
            let style = untrack(|| Environment::<AlertStyleKey>::new().get());
            let dismiss: Rc<dyn Fn()> = Rc::new(move || binding.set(false));

            style.0.make_body(AlertConfiguration {
                title: title.clone(),
                message: message.clone(),
                actions: actions.clone(),
                scrim,
                dismiss,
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
                style_motion: Some(|environment| environment.get::<AlertStyleKey>().0.motion()),
                full_window: true,
                ..FloatingKind::default()
            },
        )
    }

    /// Sets the style of alerts presented within this view.
    fn alert_style(self, style: impl AlertStyle) -> View {
        self.environment::<AlertStyleKey>(AnyAlertStyle::new(style))
    }
}

impl<V: IntoView> AlertExt for V {}

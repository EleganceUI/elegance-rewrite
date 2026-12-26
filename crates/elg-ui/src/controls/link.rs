//! The link: a clickable label that navigates or opens a destination, announced with the Link
//! accessibility role. A style draws it; the default tints it and underlines on hover.

use crate::accessibility::{AccessRole, AccessibilitySpec, with_accessibility};
use crate::controls::button::IntoLabel;
use crate::controls::control::{ControlOptions, ControlState, lower_control, update_control};
use crate::environment::EnvironmentValues;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::Prop;
use crate::events::PointerStyle;
use crate::events::callback;
use crate::events::handlers::EventExt;
use crate::graphics::decoration::DecorationExt;
use crate::graphics::shapes::{Rectangle, ShapeExt};
use crate::layout::modifiers::{FlexibleFrameOptions, ViewExt};
use crate::styles::theme::{ThemeColor, TintKey};
use crate::text::font::FontExt;
use crate::tree::ElementId;
use crate::view::update::ViewSlot;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::Alignment;
use elg_paint::{Color, ShapeStyle};
use elg_reactive::untrack;
use std::rc::Rc;

/// What a [`LinkStyle`] draws a link from: its label and interaction state. The state reads are
/// tracked, so use them in reactive arguments; the body of a style is made once.
#[derive(Clone)]
pub struct LinkConfiguration {
    label: View,
    state: ControlState,
}

impl LinkConfiguration {
    /// What the link shows.
    pub fn label(&self) -> View {
        self.label.clone()
    }

    /// Pressed, with the pointer still over it.
    pub fn is_pressed(&self) -> bool {
        self.state.pressed.get()
    }

    pub fn is_hovered(&self) -> bool {
        self.state.hovered.get()
    }

    /// False inside `.disabled(true)`.
    pub fn is_enabled(&self) -> bool {
        (self.state.enabled)()
    }

    /// Has keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.state.focused.get()
    }
}

/// How a link looks. The link handles the pointer, keys and focus itself; the style only draws.
pub trait LinkStyle: 'static {
    /// The appearance of a link, made once for it, where the environment of the link is current.
    fn make_body(&self, link: LinkConfiguration) -> View;
}

crate::environment::define_style_key! {
    any = AnyLinkStyle,
    key = LinkStyleKey,
    trait = LinkStyle,
    name = "elg.link_style",
    default = DefaultLinkStyle,
    any_doc = "A style of links as the environment holds it.",
    key_doc = "The style of the links below, which is read when a link is made.",
}

/// The style of the links inside a view.
#[crate::dot_helpers]
pub trait LinkExt: IntoView + Sized {
    fn link_style(self, style: impl LinkStyle) -> View {
        self.environment::<LinkStyleKey>(AnyLinkStyle::new(style))
    }
}

impl<V: IntoView> LinkExt for V {}

/// A clickable link control: runs an action on click or Space/Enter while focused, and reports
/// [`AccessRole::Link`] to assistive technologies.
pub struct Link {
    label: View,
    action: Rc<dyn Fn()>,
}

impl Default for Link {
    fn default() -> Self {
        Self::new(View::empty(), || {})
    }
}

#[crate::dot_helpers]
impl Link {
    pub fn new(label: impl IntoLabel, action: impl FnMut() + 'static) -> Self {
        Self {
            label: label.into_label(),
            action: callback::action(action),
        }
    }

    /// Replaces the label shown by the link.
    pub fn label(mut self, label: impl IntoLabel) -> Self {
        self.label = label.into_label();

        self
    }

    /// Replaces the action run when the link is activated.
    pub fn action(mut self, action: impl FnMut() + 'static) -> Self {
        self.action = callback::action(action);

        self
    }
}

impl IntoView for Link {
    fn into_view(self) -> View {
        let control = View::new(LinkNode {
            label: self.label,
            action: self.action,
        });

        with_accessibility(
            control,
            AccessibilitySpec {
                role: Some(AccessRole::Link),
                ..AccessibilitySpec::default()
            },
        )
    }
}

struct LinkNode {
    label: View,
    action: Rc<dyn Fn()>,
}

impl ViewNode for LinkNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let style = untrack(|| context.environment().get::<LinkStyleKey>());
        let label_slot = ViewSlot::new(self.label.clone());
        let label = label_slot.view();

        let id = lower_control(context, "Link", self.action.clone(), |state| {
            style.0.make_body(LinkConfiguration { label, state })
        });

        context
            .tree()
            .keep_binding(id, "link_label", Rc::new(label_slot));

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
            .and_then(|old| old.downcast_ref::<LinkNode>())
            .is_none()
        {
            return false;
        }

        let Some(label_slot) = context
            .tree()
            .binding(id, "link_label")
            .and_then(|entry| entry.downcast::<ViewSlot>().ok())
        else {
            return false;
        };

        if !update_control(
            context,
            id,
            "Link",
            self.action.clone(),
            ControlOptions::default(),
        ) {
            return false;
        }

        label_slot.update(&self.label);

        true
    }
}

/// The default link look: accent-tinted label with a pointing hand cursor and a subtle underline
/// when hovered or focused.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultLinkStyle;

impl LinkStyle for DefaultLinkStyle {
    fn make_body(&self, link: LinkConfiguration) -> View {
        let state = link.clone();
        let foreground = Prop::from_environment(move |environment: &EnvironmentValues| {
            if !state.is_enabled() {
                environment.color(ThemeColor::Tertiary)
            } else {
                let tint = environment.get::<TintKey>();
                if state.is_pressed() {
                    tint.with_opacity(0.65)
                } else {
                    tint
                }
            }
        });

        let state = link.clone();
        let underline = Prop::from_environment(move |environment: &EnvironmentValues| {
            let show = state.is_enabled() && (state.is_hovered() || state.is_focused());
            if show {
                let tint = environment.get::<TintKey>();
                ShapeStyle::Color(if state.is_pressed() {
                    tint.with_opacity(0.65)
                } else {
                    tint
                })
            } else {
                ShapeStyle::Color(Color::CLEAR)
            }
        });

        let state = link.clone();
        let cursor = Prop::from_fn(move || {
            if state.is_enabled() {
                PointerStyle::Pointer
            } else {
                PointerStyle::Automatic
            }
        });

        let line = Rectangle.fill(underline).frame_flexible(
            FlexibleFrameOptions::default()
                .max_width(f32::INFINITY)
                .min_height(1.0)
                .max_height(1.0),
        );

        link.label()
            .foreground_style(foreground)
            .padding_edges(elg_geometry::Edges::BOTTOM, 2.0)
            .overlay_aligned(line, Alignment::BOTTOM)
            .pointer_style(cursor)
    }
}

/// Just the label, with a pointing hand cursor while enabled.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainLinkStyle;

impl LinkStyle for PlainLinkStyle {
    fn make_body(&self, link: LinkConfiguration) -> View {
        let state = link.clone();
        let cursor = Prop::from_fn(move || {
            if state.is_enabled() {
                PointerStyle::Pointer
            } else {
                PointerStyle::Automatic
            }
        });

        link.label().pointer_style(cursor)
    }
}

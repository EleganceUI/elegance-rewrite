//! How a menu bar looks that is drawn in a window.

use crate::controls::button::ButtonConfiguration;
use crate::environment::EnvironmentValues;
use crate::environment::prop::Prop;
use crate::graphics::decoration::DecorationExt;
use crate::graphics::effects::EffectsExt;
use crate::layout::modifiers::{FlexibleFrameOptions, ViewExt};
use crate::stacks::{HStack, Spacer};
use crate::styles::theme::ThemeColor;
use crate::text::font::{Font, FontExt};
use crate::view::{IntoView, View};
use elg_geometry::EdgeInsets;
use elg_reactive::State;
use std::rc::Rc;

/// What a [`MenuBarStyle`] draws a bar from.
#[derive(Clone)]
pub struct MenuBarConfiguration {
    pub(super) titles: View,
    pub(super) placed: bool,
}

impl MenuBarConfiguration {
    /// The titles of the menus side by side. Each of them opens its menu.
    pub fn titles(&self) -> View {
        self.titles.clone()
    }

    /// The bar is a [`MenuBarView`](crate::MenuBarView) somewhere in a window, and not across its top.
    pub fn is_placed(&self) -> bool {
        self.placed
    }
}

/// What a [`MenuBarStyle`] draws the title of a menu from. The reads are tracked.
#[derive(Clone)]
pub struct MenuBarTitleConfiguration {
    pub(super) button: ButtonConfiguration,
    pub(super) open: State<bool>,
}

impl MenuBarTitleConfiguration {
    /// The title, as a text.
    pub fn label(&self) -> View {
        self.button.label()
    }

    /// The menu is open.
    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    pub fn is_hovered(&self) -> bool {
        self.button.is_hovered()
    }

    pub fn is_pressed(&self) -> bool {
        self.button.is_pressed()
    }

    /// Has keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.button.is_focused()
    }

    pub fn is_enabled(&self) -> bool {
        self.button.is_enabled()
    }
}

/// How a menu bar looks that is drawn in a window. The menus that open have a style of their own,
/// [`MenuStyle`](crate::MenuStyle), which the bar can give them as it gives them any modifier.
pub trait MenuBarStyle: 'static {
    /// The bar. The default is the titles alone where the app placed it, and else a band across the window.
    fn make_body(&self, bar: MenuBarConfiguration) -> View {
        if bar.is_placed() {
            return bar.titles();
        }

        HStack::new()
            .spacing(0.0)
            .child(bar.titles())
            .child(Spacer::new())
            .into_view()
            .frame_flexible(FlexibleFrameOptions::default().max_width(f32::INFINITY))
            .background(ThemeColor::Surface)
    }

    /// The title of one menu. The default is the text with some room around it, which fades while it is pressed.
    fn make_title(&self, title: MenuBarTitleConfiguration) -> View {
        let state = title.clone();

        title
            .label()
            .font(Font::callout())
            .padding_insets(EdgeInsets {
                top: 4.0,
                leading: 10.0,
                bottom: 4.0,
                trailing: 10.0,
            })
            .opacity(Prop::from_environment(
                move |environment: &EnvironmentValues| {
                    if !state.is_enabled() {
                        environment.token_opacity("classic.opacity.disabled.button.plain")
                    } else if state.is_pressed() {
                        environment.token_opacity("classic.opacity.pressed.button.plain")
                    } else {
                        1.0
                    }
                },
            ))
    }
}

/// The look that a menu bar has if the app gives it no other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DefaultMenuBarStyle;

impl MenuBarStyle for DefaultMenuBarStyle {}

/// A style of menu bars as the bar holds it.
pub(super) type SharedMenuBarStyle = Rc<dyn MenuBarStyle>;

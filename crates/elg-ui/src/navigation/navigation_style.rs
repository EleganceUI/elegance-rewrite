//! How a navigation stack looks around its pages: the style it is given, and the two that come
//! with it.

use crate::controls::button::{Button, ButtonExt, PlainButtonStyle};
use crate::controls::separator::Separator;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Prop};
use crate::floating::tooltip::TooltipExt;
use crate::graphics::decoration::DecorationExt;
use crate::graphics::icon::{Icon, icon};
use crate::layout::modifiers::{FlexibleFrameOptions, ViewExt};
use crate::stacks::{HStack, Spacer, VStack, ZStack};
use crate::styles::theme::TintKey;
use crate::text::Text;
use crate::text::font::{Font, FontExt, Weight};
use crate::view::branch::If;
use crate::view::{IntoView, View};
use elg_geometry::EdgeInsets;
use elg_paint::{Color, ShapeStyle};
use elg_reactive::Signal;
use std::rc::Rc;

/// What a [`NavigationStackStyle`] draws a navigation stack from.
#[derive(Clone)]
pub struct NavigationStackConfiguration {
    pub(crate) pages: View,
    pub(crate) titles: Signal<Vec<String>>,
    pub(crate) can_go_back: Signal<bool>,
    pub(crate) back: Rc<dyn Fn()>,
}

impl NavigationStackConfiguration {
    /// The pages, the one that shows being the top.
    pub fn pages(&self) -> View {
        self.pages.clone()
    }

    /// The title of the root, and then of each page that is pushed.
    pub fn titles(&self) -> Vec<String> {
        self.titles.get()
    }

    /// Whether there is a page to go back from.
    pub fn can_go_back(&self) -> bool {
        self.can_go_back.get()
    }

    /// Goes back one page.
    pub fn back(&self) {
        (self.back)();
    }
}

/// How a navigation stack looks around its pages. The body is made once for a stack, where the
/// environment of the stack is current.
pub trait NavigationStackStyle: 'static {
    fn make_body(&self, stack: NavigationStackConfiguration) -> View;
}

crate::environment::define_style_key! {
    any = AnyNavigationStackStyle,
    key = NavigationStackStyleKey,
    trait = NavigationStackStyle,
    name = "elg.navigation_stack_style",
    default = PlainNavigationStackStyle,
    any_doc = "A style of navigation stacks as the environment holds it.",
    key_doc = "The style of the navigation stacks below.",
}

/// Just the pages.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainNavigationStackStyle;

impl NavigationStackStyle for PlainNavigationStackStyle {
    fn make_body(&self, stack: NavigationStackConfiguration) -> View {
        stack.pages()
    }
}

/// How a [`BarNavigationStackStyle`] looks.
#[derive(Clone)]
pub struct BarNavigationStackStyleOptions {
    pub height: f32,
    pub background: Prop<Color>,
    pub title_font: Prop<Font>,
    /// The colour of the back button: the tint unless set.
    pub back_color: Option<Prop<Color>>,
    pub shows_divider: bool,
}

impl Default for BarNavigationStackStyleOptions {
    fn default() -> Self {
        Self {
            height: 44.0,
            background: Color::CLEAR.into_prop(),
            title_font: Font::headline().into_prop(),
            back_color: None,
            shows_divider: true,
        }
    }
}

/// A bar above the pages: the title of the page that shows in the middle, and a back button at the
/// start, with the title of the page before, while there is a page to go back from.
pub struct BarNavigationStackStyle {
    options: BarNavigationStackStyleOptions,
}

impl BarNavigationStackStyle {
    pub fn new(options: BarNavigationStackStyleOptions) -> Self {
        Self { options }
    }
}

impl Default for BarNavigationStackStyle {
    fn default() -> Self {
        Self::new(BarNavigationStackStyleOptions::default())
    }
}

impl NavigationStackStyle for BarNavigationStackStyle {
    fn make_body(&self, stack: NavigationStackConfiguration) -> View {
        let options = self.options.clone();
        let titles = stack.titles;
        let current = { Prop::from_fn(move || titles.get().last().cloned().unwrap_or_default()) };
        let previous = Prop::from_fn(move || {
            let all = titles.get();
            let title = if all.len() > 1 {
                all[all.len() - 2].clone()
            } else {
                all.last().cloned().unwrap_or_default()
            };

            if title.is_empty() {
                "Back".to_owned()
            } else {
                title
            }
        });
        let back_color = options
            .back_color
            .clone()
            .unwrap_or_else(|| Prop::from_environment(|environment| environment.get::<TintKey>()));
        let back = stack.back.clone();
        let back = Button::new(
            HStack::new()
                .spacing(2.0)
                .child(icon(Icon::ChevronLeft, 15.0, Weight::Bold))
                .child(Text::new(previous).line_limit(1)),
            move || back(),
        )
        .into_view()
        .button_style(PlainButtonStyle)
        .foreground_style(back_color)
        .tooltip("Back (Alt+Left)");
        let can_go_back = stack.can_go_back;
        let bar = ZStack::new()
            .child(
                Text::new(current)
                    .font(options.title_font.clone())
                    .line_limit(1)
                    .into_view()
                    .padding_insets(EdgeInsets::symmetric(96.0, 0.0)),
            )
            .child(
                HStack::new()
                    .child(If::new(Prop::from_fn(move || can_go_back.get()), back))
                    .child(Spacer::new()),
            )
            .into_view()
            .padding_insets(EdgeInsets::symmetric(12.0, 0.0))
            .frame_flexible(
                FlexibleFrameOptions::default()
                    .max_width(f32::INFINITY)
                    .min_height(options.height)
                    .max_height(options.height),
            )
            .background(Prop::from_environment({
                let background = options.background.clone();

                move |environment| ShapeStyle::Color(background.get(environment))
            }));
        let mut parts = VStack::new().spacing(0.0).child(bar);

        if options.shows_divider {
            parts = parts.child(Separator::horizontal());
        }

        parts.child(stack.pages()).into_view()
    }
}

/// The style of the navigation stacks inside a view.
#[crate::dot_helpers]
pub trait NavigationStackStyleExt: IntoView + Sized {
    fn navigation_stack_style(self, style: impl NavigationStackStyle) -> View {
        self.environment::<NavigationStackStyleKey>(AnyNavigationStackStyle::new(style))
    }
}

impl<V: IntoView> NavigationStackStyleExt for V {}

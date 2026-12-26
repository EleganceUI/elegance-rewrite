//! Menus: a panel of items that opens from a button, from a submenu row or at the pointer, shown
//! in the layer of the window above the views. Up and Down move through the items, Enter chooses,
//! Escape closes, Left leaves a submenu and Right enters one.

use crate::accessibility::AccessibilityExt;
use crate::controls::button::{ButtonConfiguration, ButtonStyleKey};
use crate::controls::control::{ControlOptions, lower_control_with};
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{EnvironmentScope, EnvironmentValues};
use crate::events::callback;
use crate::events::event_element::{DisabledKey, handled, handler_ref};
use crate::events::focus::FocusKey;
use crate::events::{
    EventHandler, EventResult, HoverDelay, KeyEvent, KeyKind, PointerEvent, PointerKind,
};
use crate::floating::floating_layer::MenuLevelKey;
use crate::floating::floating_view::{FloatingKind, floating_view};
use crate::floating::opened_at::{Follow, OpenedAt};
use crate::floating::popover::panel_shadow;
use crate::floating::{
    FloatingBoundary, FloatingDismiss, FloatingEdge, FloatingOptions, FloatingPlacement,
    PopupMotion,
};
use crate::graphics::decoration::DecorationExt;
use crate::graphics::effects::EffectsExt;
use crate::graphics::icon::{Icon, icon};
use crate::graphics::shapes::Shape;
use crate::layout::modifiers::{FlexibleFrameOptions, ViewExt};
use crate::stacks::{HStack, Spacer, VStack};
use crate::styles::theme::ThemeColor;
use crate::text::Text;
use crate::text::font::{Font, FontExt, Weight};
use crate::tree::{ElementId, TreeRef, WeakTreeRef};
use crate::view::branch::If;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{Alignment, EdgeInsets, HorizontalAlignment, Point, Rect, VerticalAlignment};
use elg_paint::{Color, ShapeStyle};
use elg_platform::{AccessRole, Key, PointerButton};
use elg_reactive::{State, untrack};
use std::cell::RefCell;
use std::rc::Rc;

/// What a [`MenuStyle`] draws a menu from.
#[derive(Clone)]
pub struct MenuConfiguration {
    items: View,
}

impl MenuConfiguration {
    /// The items of the menu, one under the other.
    pub fn items(&self) -> View {
        self.items.clone()
    }
}

/// What a [`MenuStyle`] draws a menu item from. The reads are tracked, so use them in reactive
/// arguments; the body is made once.
#[derive(Clone)]
pub struct MenuItemConfiguration {
    title: View,
    leading: View,
    trailing: View,
    highlighted: Rc<dyn Fn() -> bool>,
    enabled: Rc<dyn Fn() -> bool>,
    destructive: Rc<dyn Fn() -> bool>,
}

impl MenuItemConfiguration {
    pub fn title(&self) -> View {
        self.title.clone()
    }

    /// What goes before the title, such as a check mark; the empty view if nothing does.
    pub fn leading(&self) -> View {
        self.leading.clone()
    }

    /// What goes after the title, such as a shortcut; the empty view if nothing does.
    pub fn trailing(&self) -> View {
        self.trailing.clone()
    }

    /// The pointer is over the item, or it has focus.
    pub fn is_highlighted(&self) -> bool {
        (self.highlighted)()
    }

    pub fn is_enabled(&self) -> bool {
        (self.enabled)()
    }

    pub fn is_destructive(&self) -> bool {
        (self.destructive)()
    }
}

/// How menus look: the panel, and each item in it. The panel is made each time a menu opens, and
/// the items as they are made, where the environment of the view that opens the menu is current.
pub trait MenuStyle: 'static {
    fn make_body(&self, menu: MenuConfiguration) -> View;

    /// How menus come and go, submenus and context menus included: with none, at once.
    fn motion(&self) -> Option<PopupMotion> {
        None
    }

    /// One item. The default is a row of the leading view, the title, space and the trailing view,
    /// in the colour of the item, highlighted on a rounded background.
    fn make_item(&self, item: MenuItemConfiguration) -> View {
        let mut parts = Vec::new();

        if !item.leading().is_empty() {
            parts.push(item.leading());
        }

        parts.push(item.title());
        parts.push(Spacer::new().min_length(24.0).into_view());

        if !item.trailing().is_empty() {
            parts.push(item.trailing());
        }

        let colored = item.clone();
        let highlighted = item.clone();

        HStack::new()
            .alignment(VerticalAlignment::Center)
            .spacing(8.0)
            .children(parts)
            .padding_insets(EdgeInsets::symmetric(10.0, 6.0))
            .frame_flexible(
                FlexibleFrameOptions::default()
                    .max_width(f32::INFINITY)
                    .alignment(Alignment::LEADING),
            )
            .foreground_style(Prop::from_environment(move |environment| {
                if !colored.is_enabled() {
                    environment.color(ThemeColor::Tertiary)
                } else if colored.is_destructive() {
                    environment.color(ThemeColor::Danger)
                } else {
                    environment.color(ThemeColor::Primary)
                }
            }))
            .background_in(
                Prop::from_environment(move |environment| {
                    ShapeStyle::Color(
                        if highlighted.is_enabled() && highlighted.is_highlighted() {
                            environment.color(ThemeColor::Outline).with_opacity(0.55)
                        } else {
                            Color::new(0.0, 0.0, 0.0, 0.0)
                        },
                    )
                }),
                Shape::rounded_rectangle(5.0),
            )
    }
}

crate::environment::define_style_key! {
    any = AnyMenuStyle,
    key = MenuStyleKey,
    trait = MenuStyle,
    name = "elg.menu_style",
    default = DefaultMenuStyle,
    any_doc = "A style of menus as the environment holds it.",
    key_doc = "The style of the menus below.",
}

/// A raised panel with rounded corners, an outline and a shadow, at least 200 points wide, the
/// items with space around them.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultMenuStyle;

impl MenuStyle for DefaultMenuStyle {
    fn make_body(&self, menu: MenuConfiguration) -> View {
        menu.items()
            .padding(5.0)
            .frame_flexible(FlexibleFrameOptions::default().min_width(200.0))
            .background_in(ThemeColor::Surface, Shape::rounded_rectangle(9.0))
            .overlay(Shape::rounded_rectangle(9.0).stroke_border(ThemeColor::Outline, 1.0))
            .shadow(panel_shadow(12.0))
    }
}

/// Just the items.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainMenuStyle;

impl MenuStyle for PlainMenuStyle {
    fn make_body(&self, menu: MenuConfiguration) -> View {
        menu.items()
    }
}

struct MenuPanelSlot {
    body: RefCell<View>,
}

/// A panel of items, the way the style of the environment draws it.
struct MenuPanel {
    items: View,
}

impl MenuPanel {
    fn build(&self, context: &LowerContext) -> View {
        let style = untrack(|| context.environment().get::<MenuStyleKey>());
        let _environment = EnvironmentScope::enter(context.environment());

        style.0.make_body(MenuConfiguration {
            items: self.items.clone(),
        })
    }
}

impl ViewNode for MenuPanel {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let body = self.build(context);
        let id = body.lower(context);

        context.tree().add_component(
            id,
            Rc::new(MenuPanelSlot {
                body: RefCell::new(body),
            }),
        );

        id
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> crate::view::update::UpdateOutcome {
        use crate::view::update::UpdateOutcome;

        if old
            .as_any()
            .and_then(|old| old.downcast_ref::<MenuPanel>())
            .is_none()
        {
            return UpdateOutcome::Failed;
        }

        let Some(slot) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<MenuPanelSlot>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        let next = self.build(context);
        let prev = slot.body.borrow().clone();
        let outcome = next.update_outcome(&prev, id, depth + 1, context);

        match outcome {
            UpdateOutcome::Updated => {
                slot.body.replace(next);
                UpdateOutcome::Updated
            }
            UpdateOutcome::Replaced(made) => {
                slot.body.replace(next);
                context.tree().add_component(made, slot);
                UpdateOutcome::Replaced(made)
            }
            UpdateOutcome::Failed => UpdateOutcome::Failed,
        }
    }
}

/// A menu: items, one under the other, in a panel.
#[derive(Default)]
pub struct Menu {
    items: Vec<View>,
}

#[crate::dot_helpers]
impl Menu {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn child(mut self, item: impl IntoView) -> Self {
        self.items.push(item.into_view());

        self
    }

    pub fn children(mut self, items: impl IntoIterator<Item = impl IntoView>) -> Self {
        self.items
            .extend(items.into_iter().map(IntoView::into_view));

        self
    }
}

impl IntoView for Menu {
    fn into_view(self) -> View {
        View::new(MenuPanel {
            items: VStack::new()
                .alignment(HorizontalAlignment::Leading)
                .spacing(2.0)
                .children(self.items)
                .into_view(),
        })
    }
}

struct MenuRowShared {
    title: crate::view::update::ViewSlot,
    leading: Option<crate::view::update::ViewSlot>,
    trailing: Option<crate::view::update::ViewSlot>,
    destructive: RefCell<Prop<bool>>,
    environment: RefCell<EnvironmentValues>,
    swapped: State<u64>,
}

/// A row of a menu: a control that highlights as the pointer is over it or it has focus, takes
/// focus as the pointer comes, and closes the menus deeper than its own while it is hovered.
struct MenuRowNode {
    title: View,
    leading: View,
    trailing: View,
    destructive: Prop<bool>,
    action: Rc<dyn Fn()>,
    extra_key: Option<Key>,
    closes_deeper: bool,
    close_menus_first: bool,
}

impl MenuRowNode {
    fn control_parts(&self, environment: EnvironmentValues) -> (Rc<dyn Fn()>, ControlOptions) {
        let level = untrack(|| environment.get::<MenuLevelKey>());
        let focus = untrack(|| environment.get::<FocusKey>());
        let closes_deeper = self.closes_deeper;
        let hover_env = environment.clone();
        let on_hover = Rc::new(move |inside: bool, id: ElementId| {
            if !inside {
                return;
            }

            // The keys go on from the row the pointer is on.
            if let Some(focus) = &focus {
                focus.focus(Some(id), false, false);
            }

            if closes_deeper && level >= 0 {
                crate::floating::popup_host::close_menus_from(&hover_env, level + 1);
            }
        });

        let action = if self.close_menus_first {
            let inner = self.action.clone();
            let close_env = environment;

            Rc::new(move || {
                crate::floating::popup_host::close_menus_from(&close_env, 0);
                inner();
            }) as Rc<dyn Fn()>
        } else {
            self.action.clone()
        };

        (
            action,
            ControlOptions {
                no_ring: true,
                extra_key: self.extra_key,
                on_hover: Some(on_hover),
            },
        )
    }
}

impl ViewNode for MenuRowNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let environment = context.environment().clone();
        let style = untrack(|| environment.get::<MenuStyleKey>());
        let (action, options) = self.control_parts(environment.clone());
        let shared = Rc::new(MenuRowShared {
            title: crate::view::update::ViewSlot::new(self.title.clone()),
            leading: (!self.leading.is_empty())
                .then(|| crate::view::update::ViewSlot::new(self.leading.clone())),
            trailing: (!self.trailing.is_empty())
                .then(|| crate::view::update::ViewSlot::new(self.trailing.clone())),
            destructive: RefCell::new(self.destructive.clone()),
            environment: RefCell::new(environment.clone()),
            swapped: State::new(0),
        });
        let for_body = shared.clone();

        let id = lower_control_with(context, "MenuItem", action, options, move |state| {
            let (hovered, focused) = (state.hovered, state.focused);
            let destructive_shared = for_body.clone();
            let configuration = MenuItemConfiguration {
                title: for_body.title.view(),
                leading: for_body
                    .leading
                    .as_ref()
                    .map_or_else(View::empty, crate::view::update::ViewSlot::view),
                trailing: for_body
                    .trailing
                    .as_ref()
                    .map_or_else(View::empty, crate::view::update::ViewSlot::view),
                highlighted: Rc::new(move || hovered.get() || focused.get()),
                enabled: state.enabled.clone(),
                destructive: Rc::new(move || {
                    destructive_shared.swapped.get();

                    let env = destructive_shared.environment.borrow();

                    destructive_shared.destructive.borrow().get(&env)
                }),
            };
            let _environment = EnvironmentScope::enter(&environment);

            style.0.make_item(configuration)
        });

        context.tree().keep_binding(id, "menu_row", shared);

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
            .and_then(|old| old.downcast_ref::<MenuRowNode>())
        else {
            return false;
        };

        if self.leading.is_empty() != old.leading.is_empty()
            || self.trailing.is_empty() != old.trailing.is_empty()
        {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "menu_row")
            .and_then(|shared| shared.downcast::<MenuRowShared>().ok())
        else {
            return false;
        };

        let environment = context.environment().clone();
        let (action, options) = self.control_parts(environment.clone());

        if !crate::controls::control::update_control(context, id, "MenuItem", action, options) {
            return false;
        }

        shared.title.update(&self.title);
        if let Some(leading) = &shared.leading {
            leading.update(&self.leading);
        }
        if let Some(trailing) = &shared.trailing {
            trailing.update(&self.trailing);
        }
        *shared.destructive.borrow_mut() = self.destructive.clone();
        *shared.environment.borrow_mut() = environment;
        shared.swapped.set(shared.swapped.peek() + 1);

        true
    }
}

#[allow(clippy::too_many_arguments)]
fn menu_row(
    title: View,
    leading: View,
    trailing: View,
    destructive: Prop<bool>,
    action: Rc<dyn Fn()>,
    extra_key: Option<Key>,
    closes_deeper: bool,
    close_menus_first: bool,
) -> View {
    View::new(MenuRowNode {
        title,
        leading,
        trailing,
        destructive,
        action,
        extra_key,
        closes_deeper,
        close_menus_first,
    })
}

/// An item of a menu: a title that runs an action when it is chosen, by a click, or by Enter or
/// Space while it has focus. The menus close first. Disable it with `disabled`.
pub struct MenuItem {
    title: Prop<String>,
    action: Rc<dyn Fn()>,
    shortcut: Prop<String>,
    destructive: Prop<bool>,
    checked: Option<Prop<bool>>,
    image: Option<crate::graphics::image::Image>,
}

#[crate::dot_helpers]
impl MenuItem {
    pub fn new(title: impl IntoProp<String>, action: impl FnMut() + 'static) -> Self {
        Self {
            title: title.into_prop(),
            action: callback::action(action),
            shortcut: String::new().into_prop(),
            destructive: false.into_prop(),
            checked: None,
            image: None,
        }
    }

    /// A hint at the end of the row, such as "Ctrl+R". It binds no keys.
    pub fn shortcut(mut self, shortcut: impl IntoProp<String>) -> Self {
        self.shortcut = shortcut.into_prop();

        self
    }

    /// The title in the colour of danger.
    pub fn destructive(mut self, destructive: impl IntoProp<bool>) -> Self {
        self.destructive = destructive.into_prop();

        self
    }

    /// An icon in front, after the check mark if there is one: 16 points square, in the font of
    /// an icon of 15 points.
    pub fn image(mut self, image: crate::graphics::image::Image) -> Self {
        self.image = Some(image);

        self
    }

    /// A check mark in front while `checked` is true.
    pub fn checked(mut self, checked: impl IntoProp<bool>) -> Self {
        self.checked = Some(checked.into_prop());

        self
    }
}

impl IntoView for MenuItem {
    fn into_view(self) -> View {
        let check = self.checked.map(|checked| {
            If::new(checked, icon(Icon::Check, 13.0, Weight::Bold))
                .into_view()
                .frame(14.0, 14.0)
        });
        let picture = self.image.map(|image| {
            image
                .into_view()
                .font(Font::platform(15.0, Weight::Regular))
                .frame(16.0, 16.0)
        });
        let leading = match (check, picture) {
            (None, None) => View::empty(),
            (Some(one), None) | (None, Some(one)) => one,
            (Some(check), Some(picture)) => HStack::new()
                .spacing(8.0)
                .child(check)
                .child(picture)
                .into_view(),
        };
        let hint = Text::new(self.shortcut.clone())
            .font(Font::platform(12.0, Weight::Regular))
            .foreground_style(ThemeColor::Tertiary)
            .into_view();
        let trailing = match self.shortcut.static_value() {
            Some(shortcut) if shortcut.is_empty() => View::empty(),
            Some(_) => hint,
            None => {
                let shortcut = self.shortcut.clone();

                If::new(
                    Prop::from_environment(move |environment| {
                        !shortcut.get(environment).is_empty()
                    }),
                    hint,
                )
                .into_view()
            }
        };
        let action = self.action.clone();
        let title = Text::new(self.title).into_view();
        let destructive = self.destructive;

        // The menus close, then the action runs.
        menu_row(
            title,
            leading,
            trailing,
            destructive,
            action,
            None,
            true,
            true,
        )
    }
}

/// Opens its submenu once the pointer has rested on the row.
struct DelayedHover {
    open: State<bool>,
}

impl EventHandler for DelayedHover {
    fn hover_delay(&self) -> Option<HoverDelay> {
        Some(HoverDelay {
            enter: 0.25,
            exit: 0.0,
        })
    }

    fn hover(&mut self, inside: bool) -> EventResult {
        if inside {
            self.open.set(true);
        }

        EventResult::NONE
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        other
            .as_any_handler()
            .is_some_and(|other| other.is::<Self>())
    }
}

/// A row of a menu that opens a menu beside it: by a click, Enter, Space or Right, or after the
/// pointer rests on it.
pub struct Submenu {
    title: Prop<String>,
    menu: Rc<dyn Fn() -> View>,
}

impl Submenu {
    pub fn new(title: impl IntoProp<String>, menu: impl Fn() -> View + 'static) -> Self {
        Self {
            title: title.into_prop(),
            menu: Rc::new(menu),
        }
    }
}

struct SubmenuShared {
    open: State<bool>,
    inner: RefCell<View>,
}

struct SubmenuNode {
    title: Prop<String>,
    menu: Rc<dyn Fn() -> View>,
}

impl SubmenuNode {
    fn build(&self, open: State<bool>) -> View {
        let row = menu_row(
            Text::new(self.title.clone()).into_view(),
            View::empty(),
            icon(Icon::ChevronRight, 12.0, Weight::Regular),
            false.into_prop(),
            Rc::new(move || open.set(true)),
            Some(Key::Right),
            false,
            false,
        );
        let menu = self.menu.clone();
        let anchor = floating_view(
            row,
            open.binding(),
            Rc::new(move |_| menu()),
            FloatingOptions {
                // Beside the row, overlapping it a little.
                placement: FloatingPlacement {
                    edge: FloatingEdge::Trailing,
                    spacing: -2.0,
                    offset: Point::new(0.0, -4.0),
                    ..FloatingPlacement::default()
                },
                boundary: FloatingBoundary::Screen,
                dismiss: FloatingDismiss::default(),
                motion: None,
            },
            FloatingKind {
                menu: true,
                style_motion: Some(menu_motion),
                ..FloatingKind::default()
            },
        );

        handled(anchor, move |_| handler_ref(DelayedHover { open }))
    }
}

impl ViewNode for SubmenuNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let open = State::new(false);
        let inner = self.build(open);
        let id = inner.lower(context);

        context.tree().keep_binding(
            id,
            "submenu",
            Rc::new(SubmenuShared {
                open,
                inner: RefCell::new(inner),
            }),
        );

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
            .and_then(|old| old.downcast_ref::<SubmenuNode>())
            .is_none()
        {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "submenu")
            .and_then(|shared| shared.downcast::<SubmenuShared>().ok())
        else {
            return false;
        };

        let next = self.build(shared.open);
        let prev = shared.inner.borrow().clone();

        if matches!(
            next.update_outcome(&prev, id, 0, context),
            crate::view::update::UpdateOutcome::Updated
        ) {
            shared.inner.replace(next);

            true
        } else {
            false
        }
    }
}

impl IntoView for Submenu {
    fn into_view(self) -> View {
        View::new(SubmenuNode {
            title: self.title,
            menu: self.menu,
        })
    }
}

/// How the menu style of the environment says menus come and go.
fn menu_motion(environment: &EnvironmentValues) -> Option<PopupMotion> {
    environment.get::<MenuStyleKey>().0.motion()
}

/// How a menu button is made.
#[derive(Clone)]
pub struct MenuButtonOptions {
    /// Below the button, a little away from it, and above it when there is no room.
    pub placement: FloatingPlacement,
    /// A chevron after the label.
    pub shows_indicator: Prop<bool>,
    /// How the menu comes and goes; with none, what the menu style says.
    pub motion: Option<PopupMotion>,
}

impl Default for MenuButtonOptions {
    fn default() -> Self {
        Self {
            placement: FloatingPlacement {
                spacing: 4.0,
                ..FloatingPlacement::default()
            },
            shows_indicator: true.into_prop(),
            motion: None,
        }
    }
}

/// A button that opens a menu below it, drawn by the button style of the environment.
pub struct MenuButton {
    label: View,
    menu: Rc<dyn Fn() -> View>,
    options: MenuButtonOptions,
    look: Option<MenuButtonLook>,
}

/// What draws a menu button in place of the button style, from the button and whether the menu is open.
type MenuButtonLook = Rc<dyn Fn(ButtonConfiguration, State<bool>) -> View>;

#[crate::dot_helpers]
impl MenuButton {
    pub fn new(
        label: impl crate::controls::button::IntoLabel,
        menu: impl Fn() -> View + 'static,
    ) -> Self {
        Self {
            label: label.into_label(),
            menu: Rc::new(menu),
            options: MenuButtonOptions::default(),
            look: None,
        }
    }

    pub fn options(mut self, options: MenuButtonOptions) -> Self {
        self.options = options;

        self
    }

    pub(super) fn look(
        mut self,
        look: impl Fn(ButtonConfiguration, State<bool>) -> View + 'static,
    ) -> Self {
        self.look = Some(Rc::new(look));

        self
    }
}

struct MenuButtonControl {
    label: View,
    open: State<bool>,
    look: Option<MenuButtonLook>,
}

impl ViewNode for MenuButtonControl {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let style = untrack(|| context.environment().get::<ButtonStyleKey>());
        let slot = crate::view::update::ViewSlot::new(self.label.clone());
        let open = self.open;
        let look = self.look.clone();
        let slot_view = slot.view();
        let id = lower_control_with(
            context,
            "MenuButton",
            Rc::new(move || open.set(true)),
            ControlOptions::default(),
            move |state| {
                let button = ButtonConfiguration::new(slot_view, state);

                match look {
                    Some(look) => look(button, open),
                    None => style.make_body(button),
                }
            },
        );

        context
            .tree()
            .keep_binding(id, "menu_button_label", Rc::new(slot));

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
            .and_then(|old| old.downcast_ref::<MenuButtonControl>())
        else {
            return false;
        };

        let same_look = match (&self.look, &old.look) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };

        if !same_look {
            return false;
        }

        let Some(slot) = context
            .tree()
            .binding(id, "menu_button_label")
            .and_then(|slot| slot.downcast::<crate::view::update::ViewSlot>().ok())
        else {
            return false;
        };

        let open = self.open;

        if !crate::controls::control::update_control(
            context,
            id,
            "MenuButton",
            Rc::new(move || open.set(true)),
            ControlOptions::default(),
        ) {
            return false;
        }

        slot.update(&self.label);

        true
    }
}

struct MenuButtonShared {
    open: State<bool>,
    inner: RefCell<View>,
}

struct MenuButtonNode {
    label: View,
    menu: Rc<dyn Fn() -> View>,
    options: MenuButtonOptions,
    look: Option<MenuButtonLook>,
}

impl MenuButtonNode {
    fn build(&self, open: State<bool>) -> View {
        let shown_label = If::new(
            self.options.shows_indicator.clone(),
            HStack::new()
                .spacing(6.0)
                .child(self.label.clone())
                .child(icon(Icon::ChevronDown, 12.0, Weight::Bold)),
        )
        .otherwise(self.label.clone())
        .into_view();
        let button = View::new(MenuButtonControl {
            label: shown_label,
            open,
            look: self.look.clone(),
        })
        .accessibility_role(AccessRole::PopupButton);
        let menu = self.menu.clone();

        floating_view(
            button,
            open.binding(),
            Rc::new(move |_| menu()),
            FloatingOptions {
                placement: self.options.placement,
                boundary: FloatingBoundary::Screen,
                dismiss: FloatingDismiss::default(),
                motion: self.options.motion.clone(),
            },
            FloatingKind {
                menu: true,
                style_motion: Some(menu_motion),
                ..FloatingKind::default()
            },
        )
    }
}

impl ViewNode for MenuButtonNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let open = State::new(false);
        let inner = self.build(open);
        let id = inner.lower(context);

        context.tree().keep_binding(
            id,
            "menu_button",
            Rc::new(MenuButtonShared {
                open,
                inner: RefCell::new(inner),
            }),
        );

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
            .and_then(|old| old.downcast_ref::<MenuButtonNode>())
            .is_none()
        {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "menu_button")
            .and_then(|shared| shared.downcast::<MenuButtonShared>().ok())
        else {
            return false;
        };

        let next = self.build(shared.open);
        let prev = shared.inner.borrow().clone();

        if matches!(
            next.update_outcome(&prev, id, 0, context),
            crate::view::update::UpdateOutcome::Updated
        ) {
            shared.inner.replace(next);

            true
        } else {
            false
        }
    }
}

impl IntoView for MenuButton {
    fn into_view(self) -> View {
        View::new(MenuButtonNode {
            label: self.label,
            menu: self.menu,
            options: self.options,
            look: self.look,
        })
    }
}

/// Opens a menu at the pointer when the right button is released over the view, or from the keyboard
/// with the Menu key or Shift+F10.
struct ContextMenuHandler {
    open: State<bool>,
    reopen: State<u32>,
    at: Rc<RefCell<Option<OpenedAt>>>,
    options: ContextMenuOptions,
    environment: EnvironmentValues,
    /// The tree and the element, which the handler needs for where the view is drawn.
    place: Rc<RefCell<Option<(WeakTreeRef, ElementId)>>>,
}

impl ContextMenuHandler {
    fn disabled(&self) -> bool {
        untrack(|| self.environment.get::<DisabledKey>())
    }

    /// The tree and the view in it, if it has its place there.
    fn view(&self) -> Option<(TreeRef, ElementId, Rect)> {
        let place = self.place.borrow();
        let (tree, id) = place.as_ref()?;
        let tree = tree.upgrade()?;
        let frame = tree.frame(*id)?;

        Some((tree, *id, frame))
    }

    /// The place under the pointer, whose `location` is in the coordinates that the view was laid out in.
    fn at_pointer(&self, location: Point) -> Option<OpenedAt> {
        let (tree, id, frame) = self.view()?;
        let Some(follow) = &self.options.follow else {
            return OpenedAt::pointer(&tree, id, location);
        };
        let from = Point::new(location.x - frame.x, location.y - frame.y);

        Some(OpenedAt::followed(id, from, untrack(|| follow(from))))
    }

    /// Below the bottom leading corner of the view.
    fn below(&self) -> Option<OpenedAt> {
        let (_, id, frame) = self.view()?;

        Some(OpenedAt::for_view(id, Point::new(0.0, frame.height)))
    }

    fn show_at(&self, at: OpenedAt) {
        *self.at.borrow_mut() = Some(at);

        // Bump `reopen` when already open so deferred effects still close and reopen at `at`.
        if self.open.peek() {
            self.reopen.set(self.reopen.peek().wrapping_add(1));
        }

        self.open.set(true);
    }
}

impl EventHandler for ContextMenuHandler {
    fn pointer(&mut self, event: &PointerEvent, _frame: Rect) -> EventResult {
        if event.button != PointerButton::Right || self.disabled() {
            return EventResult::NONE;
        }

        // Opens on release; the press is taken so that nothing else reacts to it.
        if event.kind == PointerKind::Up
            && let Some(at) = self.at_pointer(event.location)
        {
            self.show_at(at);
        }

        EventResult {
            consumed: true,
            cancellable: true,
            ..EventResult::NONE
        }
    }

    fn key(&mut self, event: &KeyEvent) -> EventResult {
        if event.kind != KeyKind::Down || self.disabled() {
            return EventResult::NONE;
        }

        let shift_f10 = event.key == Key::Function(10) && event.modifiers.shift;

        if event.key == Key::Menu || shift_f10 {
            if let Some(at) = self.below() {
                self.show_at(at);
            }

            return EventResult::consumed();
        }

        EventResult::NONE
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.options = other.options.clone();
        self.environment = other.environment.clone();

        true
    }
}

/// How a context menu is shown.
#[derive(Clone, Default)]
pub struct ContextMenuOptions {
    follow: Option<Rc<dyn Fn(Point) -> Follow>>,
}

#[crate::dot_helpers]
impl ContextMenuOptions {
    /// For a view that scrolls or zooms what is in it by itself, such as a canvas that the app draws: the menu goes
    /// where that goes. `follow` is given where the pointer opened the menu, from the top left corner of the view, and
    /// what it returns says where that is now, or `None` once it is gone, which closes the menu. It is asked in every
    /// frame while the menu is open, and must do nothing else.
    ///
    /// ```
    /// use elg_geometry::Point;
    /// use elg_reactive::State;
    /// use elg_ui::{ContextMenuExt, IntoView, MenuItem, Rectangle};
    ///
    /// # let _scope = elg_reactive::Scope::new();
    /// let scrolled = State::new(0.0);
    /// let map = Rectangle.context_menu_with(
    ///     || MenuItem::new("Copy", || {}).into_view(),
    ///     move |options| {
    ///         options.follow(move |at| {
    ///             let y = at.y + scrolled.peek();
    ///
    ///             move || Some(Point::new(at.x, y - scrolled.peek()))
    ///         })
    ///     },
    /// );
    /// ```
    pub fn follow<F: Fn() -> Option<Point> + 'static>(
        mut self,
        follow: impl Fn(Point) -> F + 'static,
    ) -> Self {
        self.follow = Some(Rc::new(move |at| Rc::new(follow(at))));

        self
    }
}

struct ContextMenuShared {
    open: State<bool>,
    reopen: State<u32>,
    at: Rc<RefCell<Option<OpenedAt>>>,
    place: Rc<RefCell<Option<(WeakTreeRef, ElementId)>>>,
    inner: RefCell<View>,
}

struct ContextMenuNode {
    content: View,
    menu: Rc<dyn Fn() -> View>,
    options: ContextMenuOptions,
}

impl ContextMenuNode {
    fn build(&self, shared: &ContextMenuShared) -> View {
        let menu = self.menu.clone();
        let anchor = floating_view(
            self.content.clone(),
            shared.open.binding(),
            Rc::new(move |_| menu()),
            FloatingOptions {
                boundary: FloatingBoundary::Screen,
                ..FloatingOptions::default()
            },
            FloatingKind {
                menu: true,
                at: Some(shared.at.clone()),
                reopen: Some(shared.reopen),
                style_motion: Some(menu_motion),
                ..FloatingKind::default()
            },
        );
        let (open, reopen, at, place) = (
            shared.open,
            shared.reopen,
            shared.at.clone(),
            shared.place.clone(),
        );
        let options = self.options.clone();

        handled(anchor, move |context| {
            handler_ref(ContextMenuHandler {
                open,
                reopen,
                at: at.clone(),
                options: options.clone(),
                environment: context.environment().clone(),
                place: place.clone(),
            })
        })
    }
}

impl ViewNode for ContextMenuNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let shared = Rc::new(ContextMenuShared {
            open: State::new(false),
            reopen: State::new(0_u32),
            at: Rc::default(),
            place: Rc::default(),
            inner: RefCell::new(View::empty()),
        });
        let inner = self.build(&shared);
        let id = inner.lower(context);

        *shared.place.borrow_mut() = Some((context.tree().downgrade(), id));
        *shared.inner.borrow_mut() = inner;
        context.tree().keep_binding(id, "context_menu", shared);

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
            .and_then(|old| old.downcast_ref::<ContextMenuNode>())
            .is_none()
        {
            return false;
        }

        let Some(shared) = context
            .tree()
            .binding(id, "context_menu")
            .and_then(|shared| shared.downcast::<ContextMenuShared>().ok())
        else {
            return false;
        };

        let next = self.build(&shared);
        let prev = shared.inner.borrow().clone();

        if matches!(
            next.update_outcome(&prev, id, 0, context),
            crate::view::update::UpdateOutcome::Updated
        ) {
            *shared.inner.borrow_mut() = next;

            true
        } else {
            false
        }
    }
}

/// A menu that opens from a view.
#[crate::dot_helpers]
pub trait ContextMenuExt: IntoView + Sized {
    /// Shows `menu` at the pointer when the right button is released over this view, or below it
    /// when the Menu key or Shift+F10 is pressed while it has focus. It moves with what it was opened on, and closes
    /// when that is scrolled out of sight.
    fn context_menu(self, menu: impl Fn() -> View + 'static) -> View {
        self.context_menu_with(menu, |options| options)
    }

    /// The same, with the options that `options` sets on the defaults.
    fn context_menu_with(
        self,
        menu: impl Fn() -> View + 'static,
        options: impl FnOnce(ContextMenuOptions) -> ContextMenuOptions,
    ) -> View {
        View::new(ContextMenuNode {
            content: self.into_view(),
            menu: Rc::new(menu),
            options: options(ContextMenuOptions::default()),
        })
    }
}

impl<V: IntoView> ContextMenuExt for V {}

/// The style of the menus inside a view.
#[crate::dot_helpers]
pub trait MenuStyleExt: IntoView + Sized {
    fn menu_style(self, style: impl MenuStyle) -> View {
        self.environment::<MenuStyleKey>(AnyMenuStyle::new(style))
    }
}

impl<V: IntoView> MenuStyleExt for V {}

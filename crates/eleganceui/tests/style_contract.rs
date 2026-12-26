//! External-consumer style and theming contract verification.
//!
//! This integration test depends ONLY on the public `eleganceui` facade crate (never importing
//! `elg_ui` or internal crates directly). It proves that a downstream component library can:
//! - Implement custom styles for every public `*Style` trait using only public `*Configuration`
//!   accessors.
//! - Override `Theme`, `ColorScheme`, `Tint`, `FocusRingStyle`, and `Tokens` / `TokenSet`
//!   (including custom `app.*` tokens and reactive closures).
//! - Mount views using those custom styles and observe them executing at runtime.

use eleganceui::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

fn mount_and_layout(view: View) {
    let tree = TreeRef::new();
    let mount = Mount::new(&tree, &view, EnvironmentValues::new());
    let proposal = ProposedSize {
        width: Some(400.0),
        height: Some(300.0),
    };

    tree.place_settled(mount.root(), Point::default(), proposal);
}

struct CustomButtonStyle(Rc<Cell<bool>>);
impl ButtonStyle for CustomButtonStyle {
    fn make_body(&self, cfg: ButtonConfiguration) -> View {
        self.0.set(true);
        let state = cfg.clone();
        cfg.label().opacity(move || {
            if !state.is_enabled() {
                0.4
            } else if state.is_pressed() {
                0.7
            } else if state.is_hovered() || state.is_focused() {
                0.9
            } else {
                1.0
            }
        })
    }
}

struct CustomCheckboxStyle(Rc<Cell<bool>>);
impl CheckboxStyle for CustomCheckboxStyle {
    fn make_body(&self, cfg: CheckboxConfiguration) -> View {
        self.0.set(true);
        let state = cfg.clone();
        let label = cfg.label().unwrap_or_else(View::empty);
        let _ = (
            state.is_checked(),
            state.is_mixed(),
            state.is_pressed(),
            state.is_hovered(),
            state.is_focused(),
            state.is_enabled(),
        );
        let toggle = cfg.clone();
        label.on_click(move |_| toggle.toggle())
    }
}

struct CustomColorPickerStyle(Rc<Cell<bool>>);
impl ColorPickerStyle for CustomColorPickerStyle {
    fn make_body(&self, cfg: ColorPickerConfiguration) -> View {
        self.0.set(true);
        let _ = (
            cfg.color(),
            cfg.supports_opacity(),
            cfg.is_open(),
            cfg.is_enabled(),
        );
        let open_binding = cfg.open_binding();
        let setter = cfg.clone();
        let toggle = cfg.clone();

        Button::new(
            cfg.label().unwrap_or_else(|| Text::new("Pick").into_view()),
            move || {
                toggle.toggle();
            },
        )
        .into_view()
        .popover(open_binding, move || {
            let setter = setter.clone();
            Button::new("Red", move || {
                setter.set_color(Color::rgb(1.0, 0.0, 0.0));
                setter.set_open(false);
            })
        })
    }
}

struct CustomComboBoxStyle(Rc<Cell<bool>>);
impl ComboBoxStyle for CustomComboBoxStyle {
    fn make_body(&self, cfg: ComboBoxConfiguration) -> View {
        self.0.set(true);
        let _ = (cfg.is_open(), cfg.is_enabled(), cfg.open_binding());
        let toggle = cfg.clone();
        let closer = cfg.clone();
        HStack::new()
            .child(cfg.field())
            .child(Button::new("v", move || toggle.toggle()))
            .child(Button::new("x", move || closer.set_open(false)))
            .into_view()
    }
}

struct CustomDisclosureGroupStyle(Rc<Cell<bool>>);
impl DisclosureGroupStyle for CustomDisclosureGroupStyle {
    fn make_body(&self, cfg: DisclosureGroupConfiguration) -> View {
        self.0.set(true);
        let _ = (cfg.is_expanded(), cfg.is_enabled());
        let toggle = cfg.clone();
        VStack::new()
            .child(Button::new(cfg.label(), move || toggle.toggle()))
            .child(cfg.content())
            .into_view()
    }
}

struct CustomLinkStyle(Rc<Cell<bool>>);
impl LinkStyle for CustomLinkStyle {
    fn make_body(&self, cfg: LinkConfiguration) -> View {
        self.0.set(true);
        let _ = (
            cfg.is_pressed(),
            cfg.is_hovered(),
            cfg.is_focused(),
            cfg.is_enabled(),
        );
        cfg.label().foreground_style(ThemeColor::Accent)
    }
}

struct CustomNumberInputStyle(Rc<Cell<bool>>);
impl NumberInputStyle for CustomNumberInputStyle {
    fn make_body(&self, cfg: NumberInputConfiguration) -> View {
        self.0.set(true);
        let _ = (
            cfg.can_increment(),
            cfg.can_decrement(),
            cfg.shows_buttons(),
            cfg.is_focused(),
            cfg.is_hovered(),
            cfg.is_enabled(),
        );
        let inc = cfg.clone();
        let dec = cfg.clone();
        HStack::new()
            .child(cfg.field())
            .child(Button::new("-", move || dec.decrement()))
            .child(Button::new("+", move || inc.increment()))
            .into_view()
    }
}

struct CustomPickerStyle(Rc<Cell<bool>>);
impl PickerStyle for CustomPickerStyle {
    fn make_body(&self, cfg: PickerConfiguration) -> View {
        self.0.set(true);
        let _ = (cfg.labels(), cfg.selected(), cfg.is_enabled());
        let items: Vec<View> = cfg
            .labels()
            .iter()
            .enumerate()
            .map(|(idx, label)| {
                let pick = cfg.clone();
                Button::new(label.clone(), move || pick.select(idx)).into_view()
            })
            .collect();
        HStack::new().children(items).into_view()
    }
}

struct CustomProgressStyle(Rc<Cell<bool>>);
impl ProgressStyle for CustomProgressStyle {
    fn make_body(&self, cfg: ProgressConfiguration) -> View {
        self.0.set(true);
        let _ = (cfg.fraction(), cfg.fraction_prop());
        Rectangle().fill(ThemeColor::Accent).frame(80.0, 6.0)
    }
}

struct CustomRangeSliderStyle(Rc<Cell<bool>>);
impl RangeSliderStyle for CustomRangeSliderStyle {
    fn make_track(&self, cfg: RangeSliderConfiguration) -> View {
        self.0.set(true);
        let _ = (
            cfg.low_fraction(),
            cfg.high_fraction(),
            cfg.active_thumb(),
            cfg.is_pressed(),
            cfg.is_hovered(),
            cfg.is_focused(),
            cfg.is_enabled(),
        );
        Rectangle().fill(ThemeColor::Outline).frame(100.0, 4.0)
    }

    fn make_thumb(&self, cfg: RangeSliderConfiguration, thumb: RangeThumb) -> View {
        let _ = cfg.is_thumb_pressed(thumb);
        Circle().fill(ThemeColor::Accent).frame(14.0, 14.0)
    }
}

struct CustomRowStyle(Rc<Cell<bool>>);
impl RowStyle for CustomRowStyle {
    fn make_body(&self, cfg: RowConfiguration) -> View {
        self.0.set(true);
        let _ = (
            cfg.axis(),
            cfg.is_selected(),
            cfg.is_hovered(),
            cfg.is_focused(),
            cfg.is_enabled(),
        );
        cfg.content().padding(4.0)
    }
}

struct CustomSliderStyle(Rc<Cell<bool>>);
impl SliderStyle for CustomSliderStyle {
    fn make_track(&self, cfg: SliderConfiguration) -> View {
        self.0.set(true);
        let _ = (
            cfg.fraction(),
            cfg.is_pressed(),
            cfg.is_hovered(),
            cfg.is_focused(),
            cfg.is_enabled(),
        );
        Rectangle().fill(ThemeColor::Outline).frame(100.0, 4.0)
    }

    fn make_thumb(&self, _cfg: SliderConfiguration) -> View {
        Circle().fill(ThemeColor::Accent).frame(14.0, 14.0)
    }
}

struct CustomStepperStyle(Rc<Cell<bool>>);
impl StepperStyle for CustomStepperStyle {
    fn make_body(&self, cfg: StepperConfiguration) -> View {
        self.0.set(true);
        let _ = (cfg.can_increment(), cfg.can_decrement(), cfg.is_enabled());
        let inc = cfg.clone();
        let dec = cfg.clone();
        HStack::new()
            .child(cfg.label().unwrap_or_else(View::empty))
            .child(Button::new("-", move || dec.decrement()))
            .child(Button::new("+", move || inc.increment()))
            .into_view()
    }
}

struct CustomTableStyle(Rc<Cell<bool>>);
impl TableStyle for CustomTableStyle {
    fn make_body(&self, cfg: TableConfiguration) -> View {
        self.0.set(true);
        VStack::new()
            .child(cfg.header())
            .child(cfg.body())
            .into_view()
    }
}

struct CustomTabViewStyle(Rc<Cell<bool>>);
impl TabViewStyle for CustomTabViewStyle {
    fn make_body(&self, cfg: TabViewConfiguration) -> View {
        self.0.set(true);
        let _ = (cfg.placement(), cfg.selected(), cfg.is_enabled());
        let buttons: Vec<View> = cfg
            .labels()
            .iter()
            .enumerate()
            .map(|(idx, label)| {
                let select = cfg.clone();
                Button::new(label.clone(), move || select.select(idx)).into_view()
            })
            .collect();
        VStack::new()
            .child(HStack::new().children(buttons))
            .child(cfg.content())
            .into_view()
    }
}

struct CustomToggleStyle(Rc<Cell<bool>>);
impl ToggleStyle for CustomToggleStyle {
    fn make_body(&self, cfg: ToggleConfiguration) -> View {
        self.0.set(true);
        let _ = (
            cfg.is_on(),
            cfg.is_pressed(),
            cfg.is_hovered(),
            cfg.is_focused(),
            cfg.is_enabled(),
        );
        let toggle = cfg.clone();
        Button::new(cfg.label().unwrap_or_else(View::empty), move || {
            toggle.toggle()
        })
        .into_view()
    }
}

struct CustomAlertStyle;
impl AlertStyle for CustomAlertStyle {
    fn make_body(&self, cfg: AlertConfiguration) -> View {
        let mut stack = VStack::new().child(Text::new(cfg.title()));
        if let Some(msg) = cfg.message() {
            stack = stack.child(Text::new(msg));
        }
        let _ = cfg.scrim();
        for action in cfg.actions() {
            let action = action.clone();
            let dismiss = cfg.clone();
            let _ = action.role();
            stack = stack.child(Button::new(action.label().to_owned(), move || {
                dismiss.dismiss();
                action.run();
            }));
        }
        stack.into_view()
    }
}

struct CustomPopoverStyle;
impl PopoverStyle for CustomPopoverStyle {
    fn make_body(&self, cfg: PopoverConfiguration) -> View {
        let padding = if cfg.is_padded() { 10.0 } else { 0.0 };
        cfg.content().padding(padding)
    }
}

struct CustomSheetStyle;
impl SheetStyle for CustomSheetStyle {
    fn make_body(&self, cfg: SheetConfiguration) -> View {
        let _ = (cfg.is_padded(), cfg.dismiss_on_scrim(), cfg.scrim());
        let dismiss = cfg.clone();
        VStack::new()
            .child(cfg.content())
            .child(Button::new("Close", move || dismiss.dismiss()))
            .into_view()
    }
}

struct CustomTooltipStyle;
impl TooltipStyle for CustomTooltipStyle {
    fn make_body(&self, cfg: TooltipConfiguration) -> View {
        cfg.content().padding(6.0)
    }
}

struct CustomMenuStyle;
impl MenuStyle for CustomMenuStyle {
    fn make_body(&self, cfg: MenuConfiguration) -> View {
        cfg.items().padding(4.0)
    }

    fn make_item(&self, item: MenuItemConfiguration) -> View {
        let _ = (
            item.is_highlighted(),
            item.is_enabled(),
            item.is_destructive(),
        );
        HStack::new()
            .child(item.leading())
            .child(item.title())
            .child(item.trailing())
            .into_view()
    }
}

struct CustomMenuBarStyle;
impl MenuBarStyle for CustomMenuBarStyle {
    fn make_body(&self, bar: MenuBarConfiguration) -> View {
        let _ = bar.is_placed();
        bar.titles()
    }

    fn make_title(&self, title: MenuBarTitleConfiguration) -> View {
        let _ = (
            title.is_open(),
            title.is_hovered(),
            title.is_pressed(),
            title.is_focused(),
            title.is_enabled(),
        );
        title.label().padding(4.0)
    }
}

struct CustomNavigationStackStyle(Rc<Cell<bool>>);
impl NavigationStackStyle for CustomNavigationStackStyle {
    fn make_body(&self, cfg: NavigationStackConfiguration) -> View {
        self.0.set(true);
        let _ = (cfg.titles(), cfg.can_go_back());
        let back = cfg.clone();
        VStack::new()
            .child(Button::new("Back", move || back.back()))
            .child(cfg.pages())
            .into_view()
    }
}

struct CustomTextFieldStyle(Rc<Cell<bool>>);
impl TextFieldStyle for CustomTextFieldStyle {
    fn make_body(&self, cfg: TextFieldConfiguration) -> View {
        self.0.set(true);
        let _ = (
            cfg.is_focused(),
            cfg.is_hovered(),
            cfg.is_enabled(),
            cfg.is_read_only(),
        );
        cfg.field().padding(6.0)
    }
}

#[test]
fn external_consumer_can_implement_and_mount_all_public_styles() {
    let flag = || Rc::new(Cell::new(false));
    let (
        btn_called,
        chk_called,
        cp_called,
        cb_called,
        disc_called,
        link_called,
        num_called,
        pick_called,
        prog_called,
        rslider_called,
        row_called,
        slider_called,
        step_called,
        table_called,
        tabs_called,
        toggle_called,
        nav_called,
        tf_called,
    ) = (
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
        flag(),
    );

    let checked = State::new(false);
    let color = State::new(Color::rgb(0.2, 0.4, 0.8));
    let combo = State::new(String::from("Alpha"));
    let num = State::new(5.0_f64);
    let pick = State::new(0_usize);
    let range = State::new(0.2_f32..=0.8_f32);
    let slider = State::new(0.5_f32);
    let step = State::new(1.0_f64);
    let tab = State::new(0_usize);
    let on = State::new(true);
    let path = State::new(Vec::<u32>::new());
    let text = State::new(String::new());
    let selected_row = State::new(Some(0_usize));
    let shown = State::new(false);

    let menu_bar = MenuBar::new();
    menu_bar.set_style(CustomMenuBarStyle);

    let view = VStack::new()
        .child(
            Button::new("Press", || {})
                .into_view()
                .button_style(CustomButtonStyle(btn_called.clone())),
        )
        .child(
            Checkbox::new("Check", checked)
                .into_view()
                .checkbox_style(CustomCheckboxStyle(chk_called.clone())),
        )
        .child(
            ColorPicker::new("Color", color)
                .into_view()
                .color_picker_style(CustomColorPickerStyle(cp_called.clone())),
        )
        .child(
            ComboBox::new("Pick", combo, ["Alpha", "Beta"])
                .into_view()
                .combo_box_style(CustomComboBoxStyle(cb_called.clone())),
        )
        .child(
            DisclosureGroup::uncontrolled("More")
                .content(Text::new("Body"))
                .into_view()
                .disclosure_group_style(CustomDisclosureGroupStyle(disc_called.clone())),
        )
        .child(
            Link::new("Docs", || {})
                .into_view()
                .link_style(CustomLinkStyle(link_called.clone())),
        )
        .child(
            NumberInput::new(num)
                .into_view()
                .number_input_style(CustomNumberInputStyle(num_called.clone())),
        )
        .child(
            Picker::new(pick, [(0, "A"), (1, "B")])
                .into_view()
                .picker_style(CustomPickerStyle(pick_called.clone())),
        )
        .child(
            Progress::new(0.4)
                .into_view()
                .progress_style(CustomProgressStyle(prog_called.clone())),
        )
        .child(
            RangeSlider::new(range)
                .into_view()
                .range_slider_style(CustomRangeSliderStyle(rslider_called.clone())),
        )
        .child(
            VStack::new()
                .child(ForEach::new(
                    vec![0_usize],
                    |id| *id,
                    |id| Text::new(format!("{id}")),
                ))
                .into_view()
                .selection(selected_row)
                .row_style(CustomRowStyle(row_called.clone())),
        )
        .child(
            Slider::new(slider)
                .into_view()
                .slider_style(CustomSliderStyle(slider_called.clone())),
        )
        .child(
            Stepper::new(step)
                .into_view()
                .stepper_style(CustomStepperStyle(step_called.clone())),
        )
        .child(
            Table::new(vec![1_u32], |v| *v)
                .column(TableColumn::new("ID", |v: &u32| Text::new(v.to_string())))
                .into_view()
                .table_style(CustomTableStyle(table_called.clone())),
        )
        .child(
            TabView::new(tab)
                .tab(0, "One", Text::new("First"))
                .into_view()
                .tab_view_style(CustomTabViewStyle(tabs_called.clone())),
        )
        .child(
            Toggle::new("Switch", on)
                .into_view()
                .toggle_style(CustomToggleStyle(toggle_called.clone())),
        )
        .child(
            NavigationStack::new(path, Text::new("Root"), |r: &u32| Text::new(r.to_string()))
                .into_view()
                .navigation_stack_style(CustomNavigationStackStyle(nav_called.clone())),
        )
        .child(
            TextField::new("Name", text)
                .into_view()
                .text_field_style(CustomTextFieldStyle(tf_called.clone())),
        )
        .into_view()
        .alert_style(CustomAlertStyle)
        .popover_style(CustomPopoverStyle)
        .sheet_style(CustomSheetStyle)
        .tooltip_style(CustomTooltipStyle)
        .menu_style(CustomMenuStyle)
        .popover(shown, || Text::new("Pop"))
        .sheet(shown, || Text::new("Sheet"))
        .alert(shown, "Title", "Message", [AlertAction::cancel("OK")])
        .tooltip("Tip");

    mount_and_layout(view);

    for (name, called) in [
        ("ButtonStyle", btn_called),
        ("CheckboxStyle", chk_called),
        ("ColorPickerStyle", cp_called),
        ("ComboBoxStyle", cb_called),
        ("DisclosureGroupStyle", disc_called),
        ("LinkStyle", link_called),
        ("NumberInputStyle", num_called),
        ("PickerStyle", pick_called),
        ("ProgressStyle", prog_called),
        ("RangeSliderStyle", rslider_called),
        ("RowStyle", row_called),
        ("SliderStyle", slider_called),
        ("StepperStyle", step_called),
        ("TableStyle", table_called),
        ("TabViewStyle", tabs_called),
        ("ToggleStyle", toggle_called),
        ("NavigationStackStyle", nav_called),
        ("TextFieldStyle", tf_called),
    ] {
        assert!(called.get(), "{name} was not invoked on mount");
    }
}

#[test]
fn external_consumer_can_customize_theme_tokens_and_focus_ring() {
    let brand_light = Color::rgb(0.1, 0.5, 0.9);
    let brand_dark = Color::rgb(0.4, 0.75, 1.0);
    let high_contrast = State::new(false);

    // Theme::default() derives from Tokens::shipped() and can be customized via struct update.
    let mut custom_theme = Theme::default();
    custom_theme.light.accent = brand_light;
    custom_theme.dark.accent = brand_dark;

    // TokenSet supports scheme-aware overrides and custom `app.*` namespace tokens.
    let token_overrides = TokenSet::new()
        .colour_schemes("color.accent", brand_light, brand_dark)
        .colour_schemes("app.brand.card", Color::WHITE, Color::BLACK)
        .opacity_schemes("app.brand.dim", 0.5, 0.7)
        .length_schemes("app.brand.gap", 8.0, 12.0);

    let tokens = Tokens::shipped().replaced_by(&token_overrides);
    assert_eq!(
        tokens.colour("app.brand.card", ColorScheme::Light),
        Color::WHITE
    );
    assert_eq!(
        tokens.colour("app.brand.card", ColorScheme::Dark),
        Color::BLACK
    );
    assert_eq!(tokens.opacity("app.brand.dim", ColorScheme::Light), 0.5);
    assert_eq!(tokens.length("app.brand.gap", ColorScheme::Dark), 12.0);

    let observed_accent = Rc::new(Cell::new(Color::CLEAR));
    let observed_ring_width = Rc::new(Cell::new(0.0_f32));
    let probe = Rectangle()
        .fill(Prop::from_environment({
            let observed_accent = observed_accent.clone();
            let observed_ring_width = observed_ring_width.clone();

            move |env: &EnvironmentValues| {
                observed_accent.set(env.color(ThemeColor::Accent));
                observed_ring_width.set(env.focus_ring().width);

                ShapeStyle::Color(env.token_colour("app.brand.card"))
            }
        }))
        .frame(40.0, 40.0)
        .theme(custom_theme)
        .tokens(token_overrides)
        .color_scheme(ColorScheme::Dark)
        .tint(brand_dark)
        .focus_ring(move || {
            if high_contrast.get() {
                FocusRingStyle::new().width(4.0)
            } else {
                FocusRingStyle::new().width(2.5)
            }
        });

    mount_and_layout(probe);

    assert_eq!(observed_accent.get(), brand_dark);
    assert_eq!(observed_ring_width.get(), 2.5);
}

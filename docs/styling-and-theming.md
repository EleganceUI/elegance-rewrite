# Styling and Theming Contract (v1.0)

Elegance separates control behavior from appearance across three composable layers:
**Design Tokens**, **Semantic Themes**, and **Control Style Traits**.

All types described below are re-exported from `eleganceui` and `eleganceui::prelude::*`.

## 1. Design Tokens (`Tokens`, `TokenSet`, `TokensKey`)

Design tokens are named values resolved against the current `ColorScheme` (`Light` or `Dark`).

- **Token kinds (`TokenKind`)**: `Colour`, `Fill`, `Opacity`, `Length`, `FontSize`, `FontWeight`,
  and `Shadow`.
- **Reading tokens**: `EnvironmentValues::token_colour`, `token_opacity`, `token_length`,
  `token_font_size`, `token_font_weight`, and `token_shadow` perform tracked reads against both
  `TokensKey` and `ColorSchemeKey`.
- **Overriding tokens**: Apply `.tokens(set)` on any view subtree to layer a `TokenSet` over the
  outer tokens.
  - Built-in tokens must retain their `TokenKind` when overridden.
  - Application-specific tokens must start with the `app.` prefix (for example `app.brand.card`).
  - Use scheme helpers (`colour_schemes`, `opacity_schemes`, `length_schemes`, `fill_schemes`,
    `shadow_schemes`, or `token_schemes`) to define separate light and dark values.
- **v1.0 stability**: Shipped token names keep their `TokenKind` across minor versions.

## 2. Semantic Themes (`Theme`, `ThemeColors`, `BlurTokens`, `ColorScheme`)

`Theme` maps semantic UI roles (`ThemeColor` and `ThemeBlur`) for both `Light` and `Dark` schemes.

- `Theme::default()` derives a theme from `Tokens::shipped()`.
- `Theme::classic()` provides the built-in classic palette and blur radii.
- `Theme::from_tokens(&tokens)` builds a `Theme` from any `Tokens` layer.
- All fields on `Theme`, `ThemeColors`, and `BlurTokens` are public and `Copy`, allowing
  downstream crates to derive variants with struct update syntax.
- Subtree modifiers:
  - `.theme(theme)` sets `ThemeKey` (accepts static values or reactive `IntoProp<Theme>`).
  - `.color_scheme(scheme)` sets `ColorSchemeKey` (`.light` / `.dark` in `elg!`).
  - `.tint(color)` sets `TintKey` (active accent color for controls).
  - `.focus_ring(style)` / `.focus_ring_with(|s| ...)` merges `FocusRingStyle` overrides onto
    `FocusRingKey` (accepts static values or reactive closures).

## 3. Control Style Traits (`*Style` & `*Configuration`)

Every styleable control follows one uniform extension contract:

1. **Trait (`*Style: 'static`)**: Builds the control's visual body (`make_body`, or
   `make_track` / `make_fill` / `make_thumb` for sliders). Built-in controls own pointer handling,
   keyboard shortcuts, focus, accessibility, and state transitions; styles only draw.
2. **Configuration (`*Configuration: Clone`)**: Passed to the style method with public accessors
   for sub-views (`label()`, `content()`, `field()`, `items()`, etc.) and tracked state readers
   (`is_enabled()`, `is_hovered()`, `is_pressed()`, `is_focused()`, `is_open()`, `selected()`,
   etc.).
3. **Single-build rule**: `make_body` is called once per mount (or per popup open for floating
   panels) with the control's environment active. Always read reactive state inside `Prop`
   closures or reactive modifiers so only affected properties update when state changes.
4. **Installation**: Each subtree style trait pairs with `Any*Style`, `*StyleKey`, and a
   `.*_style(...)` view modifier in `eleganceui::prelude::*`. `MenuBarStyle` is installed at the
   app level via `App::menu_bar_style` or `MenuBar::set_style`.

### Complete v1.0 Public Style Trait Matrix

| Control / Surface | Style Trait | Configuration Type(s) | Modifier / Setter |
|---|---|---|---|
| `Button` | `ButtonStyle` | `ButtonConfiguration` | `.button_style(...)` |
| `Checkbox` | `CheckboxStyle` | `CheckboxConfiguration` | `.checkbox_style(...)` |
| `ColorPicker` | `ColorPickerStyle` | `ColorPickerConfiguration` | `.color_picker_style(...)` |
| `ComboBox` | `ComboBoxStyle` | `ComboBoxConfiguration` | `.combo_box_style(...)` |
| `DisclosureGroup` | `DisclosureGroupStyle` | `DisclosureGroupConfiguration` | `.disclosure_group_style(...)` |
| `Link` | `LinkStyle` | `LinkConfiguration` | `.link_style(...)` |
| `NumberInput` | `NumberInputStyle` | `NumberInputConfiguration` | `.number_input_style(...)` |
| `Picker` | `PickerStyle` | `PickerConfiguration` | `.picker_style(...)` |
| `Progress` | `ProgressStyle` | `ProgressConfiguration` | `.progress_style(...)` |
| `RangeSlider` | `RangeSliderStyle` | `RangeSliderConfiguration` | `.range_slider_style(...)` |
| Selectable rows | `RowStyle` | `RowConfiguration` | `.row_style(...)` |
| `Slider` | `SliderStyle` | `SliderConfiguration` | `.slider_style(...)` |
| `Stepper` | `StepperStyle` | `StepperConfiguration` | `.stepper_style(...)` |
| `Table` | `TableStyle` | `TableConfiguration` | `.table_style(...)` |
| `TabView` | `TabViewStyle` | `TabViewConfiguration` | `.tab_view_style(...)` |
| `Toggle` | `ToggleStyle` | `ToggleConfiguration` | `.toggle_style(...)` |
| `TextField` / `TextArea` | `TextFieldStyle` | `TextFieldConfiguration` | `.text_field_style(...)` |
| `Alert` | `AlertStyle` | `AlertConfiguration` | `.alert_style(...)` |
| `Popover` | `PopoverStyle` | `PopoverConfiguration` | `.popover_style(...)` |
| `Sheet` | `SheetStyle` | `SheetConfiguration` | `.sheet_style(...)` |
| `Tooltip` | `TooltipStyle` | `TooltipConfiguration` | `.tooltip_style(...)` |
| `Menu` / `MenuButton` | `MenuStyle` | `MenuConfiguration`, `MenuItemConfiguration` | `.menu_style(...)` |
| `MenuBar` / `MenuBarView` | `MenuBarStyle` | `MenuBarConfiguration`, `MenuBarTitleConfiguration` | `App::menu_bar_style` / `MenuBar::set_style` |
| `NavigationStack` | `NavigationStackStyle` | `NavigationStackConfiguration` | `.navigation_stack_style(...)` |

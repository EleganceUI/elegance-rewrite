//! Buttons: how each of the three styles draws in each state, as the C++ reference drawings have
//! them (the sizes and the colours; glyphs are runs here and boxes there), and what presses, keys,
//! focus and being disabled do to them.

mod common;

use common::Window;
use elg_geometry::Size;
use elg_paint::{Color, ShapeStyle};
use elg_platform::{Key, PointerButton};
use elg_reactive::{State, flush_effects};
use elg_render::display::{Command, RectCommand};
use elg_ui::{
    BorderedButtonStyle, Button, ButtonExt, ButtonStyle, ColorScheme, ColorSchemeKey,
    EnvironmentExt, EventExt, IntoView, KeyKind, PlainButtonStyle, PointerKind,
    ProminentButtonStyle, Theme, ThemeKey, TintExt, View,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 5e-4
}

fn colour_is(color: Color, r: f32, g: f32, b: f32, a: f32) -> bool {
    near(color.r, r) && near(color.g, g) && near(color.b, b) && near(color.a, a)
}

fn plain_colour(style: &ShapeStyle) -> Color {
    match style {
        ShapeStyle::Color(color) => *color,
        other => panic!("not a colour: {other:?}"),
    }
}

fn rect(command: &Command) -> &RectCommand {
    match command {
        Command::Rect(rect) => rect,
        other => panic!("not a rectangle: {other:?}"),
    }
}

fn save(style: impl ButtonStyle) -> View {
    Button::new("Save", || {}).into_view().button_style(style)
}

/// A button in the window's corner, as the golden scenes have it, in the classic theme whose
/// colours the C++ reference drawings have.
fn window(view: View) -> Window {
    Window::fill(view.environment::<ThemeKey>(Theme::classic()))
}

fn paint(window: &Window) -> Vec<Command> {
    window.tree.paint(window.root, 1.0).commands
}

/// The glyph colour of the run in `commands`.
fn text_colour(commands: &[Command]) -> Color {
    commands
        .iter()
        .find_map(|command| match command {
            Command::Glyphs(run) => run.solid_color(),
            _ => None,
        })
        .expect("a run of glyphs")
}

fn tab(window: &mut Window) {
    window.key(KeyKind::Down, Key::Tab);
    flush_effects();
}

const INSIDE: (f32, f32) = (12.0, 12.0);

#[test]
fn a_prominent_button_is_the_label_with_the_padding_on_a_rounded_rectangle_in_the_tint() {
    let window = window(save(ProminentButtonStyle));
    let commands = paint(&window);
    let shape = rect(&commands[0]);

    // 34.77 by 20.43 for the semibold label, 14 across and 7 up and down around it.
    let frame = window.tree.frame(window.root).expect("placed");

    assert!((frame.width - 62.77).abs() < 0.02 && (frame.height - 34.43).abs() < 0.02);
    assert_eq!((frame.x, frame.y), (0.0, 0.0));
    assert!((shape.rect.width - 62.77).abs() < 0.02);
    assert_eq!(shape.radii.top_left, 8.0);
    assert!(colour_is(
        plain_colour(&shape.fill),
        0.0392,
        0.5176,
        1.0,
        1.0
    ));
    assert!(colour_is(text_colour(&commands), 1.0, 1.0, 1.0, 1.0));
    assert_eq!(commands.len(), 2);
}

#[test]
fn the_sizes_of_the_three_styles_are_those_of_the_reference_drawings() {
    let size = |style: Box<dyn Fn() -> View>| -> Size {
        let window = window(style());

        window.tree.frame(window.root).expect("placed").size()
    };
    let prominent = size(Box::new(|| save(ProminentButtonStyle)));
    let bordered = size(Box::new(|| save(BorderedButtonStyle)));
    let plain = size(Box::new(|| save(PlainButtonStyle)));

    for size in [prominent, bordered] {
        assert!((size.width - 62.77).abs() < 0.02, "{size:?}");
        assert!((size.height - 34.43).abs() < 0.02, "{size:?}");
    }

    assert!((plain.width - 32.73).abs() < 0.02, "{plain:?}");
    assert!((plain.height - 20.43).abs() < 0.02, "{plain:?}");
}

#[test]
fn the_prominent_fill_follows_the_state_and_the_label_stays_white() {
    let mut window = window(save(ProminentButtonStyle));
    let fill = |window: &Window| plain_colour(&rect(&paint(window)[0]).fill);

    assert!(colour_is(fill(&window), 0.0392, 0.5176, 1.0, 1.0));

    window.move_to(INSIDE.0, INSIDE.1);

    flush_effects();

    assert!(colour_is(fill(&window), 0.1833, 0.5900, 1.0, 1.0), "hover");

    window.down(INSIDE.0, INSIDE.1);

    flush_effects();

    // The pointer is also over it, and pressed shows.
    assert!(
        colour_is(fill(&window), 0.0314, 0.4141, 0.8, 1.0),
        "pressed"
    );

    window.up(INSIDE.0, INSIDE.1);

    flush_effects();

    assert!(
        colour_is(fill(&window), 0.1833, 0.5900, 1.0, 1.0),
        "hover again"
    );
}

#[test]
fn a_disabled_prominent_button_is_a_faint_fill_with_a_white_label() {
    let window = window(save(ProminentButtonStyle).disabled(true));
    let commands = paint(&window);

    assert!(colour_is(
        plain_colour(&rect(&commands[0]).fill),
        0.0392,
        0.5176,
        1.0,
        0.4
    ));
    assert!(colour_is(text_colour(&commands), 1.0, 1.0, 1.0, 1.0));
}

#[test]
fn a_tint_changes_the_prominent_fill_in_every_state() {
    let red = Color::new(1.0, 0.2314, 0.1882, 1.0);
    let mut window = window(save(ProminentButtonStyle).tint(red));
    let fill = |window: &Window| plain_colour(&rect(&paint(window)[0]).fill);

    assert!(colour_is(fill(&window), 1.0, 0.2314, 0.1882, 1.0));

    window.move_to(INSIDE.0, INSIDE.1);

    flush_effects();

    assert!(colour_is(fill(&window), 1.0, 0.3467, 0.3100, 1.0));
}

#[test]
fn a_bordered_button_is_a_raised_surface_with_an_outline_drawn_last() {
    let mut window = window(save(BorderedButtonStyle));
    let commands = paint(&window);

    assert_eq!(commands.len(), 3);
    assert!(colour_is(
        plain_colour(&rect(&commands[0]).fill),
        0.9255,
        0.9255,
        0.9373,
        1.0
    ));
    assert!(colour_is(text_colour(&commands), 0.0392, 0.5176, 1.0, 1.0));

    let outline = rect(&commands[2]);

    assert!(colour_is(outline.border, 0.8196, 0.8196, 0.8392, 1.0));
    assert_eq!(outline.border_width, 1.0);
    assert_eq!(outline.radii.top_left, 8.0);

    window.move_to(INSIDE.0, INSIDE.1);

    flush_effects();

    assert!(colour_is(
        plain_colour(&rect(&paint(&window)[0]).fill),
        0.8884,
        0.8884,
        0.9029,
        1.0
    ));

    window.down(INSIDE.0, INSIDE.1);

    flush_effects();

    assert!(colour_is(
        plain_colour(&rect(&paint(&window)[0]).fill),
        0.8620,
        0.8620,
        0.8784,
        1.0
    ));
}

#[test]
fn a_disabled_bordered_button_keeps_its_fill_and_greys_the_label() {
    let window = window(save(BorderedButtonStyle).disabled(true));
    let commands = paint(&window);

    assert!(colour_is(
        plain_colour(&rect(&commands[0]).fill),
        0.9255,
        0.9255,
        0.9373,
        1.0
    ));
    assert!(colour_is(
        text_colour(&commands),
        0.6824,
        0.6824,
        0.6980,
        1.0
    ));
}

#[test]
fn the_bordered_style_in_the_dark_scheme_has_the_dark_colours() {
    let view = save(BorderedButtonStyle).environment::<ColorSchemeKey>(ColorScheme::Dark);
    let mut window = window(view);
    let fill = |window: &Window| plain_colour(&rect(&paint(window)[0]).fill);

    assert!(colour_is(fill(&window), 0.2275, 0.2275, 0.2353, 1.0));

    window.move_to(INSIDE.0, INSIDE.1);

    flush_effects();

    assert!(colour_is(fill(&window), 0.2467, 0.2467, 0.2545, 1.0));

    window.down(INSIDE.0, INSIDE.1);

    flush_effects();

    assert!(colour_is(fill(&window), 0.2604, 0.2604, 0.2682, 1.0));
    assert!(colour_is(
        rect(paint(&window).last().expect("the outline")).border,
        0.2824,
        0.2824,
        0.2902,
        1.0
    ));
}

#[test]
fn a_plain_button_is_just_the_label_dimmed_while_pressed_or_disabled() {
    let mut window = window(save(PlainButtonStyle));
    let commands = paint(&window);

    // Text only, in the foreground of the environment, and the button is the size of the label.
    assert_eq!(commands.len(), 1);
    assert!(colour_is(
        text_colour(&commands),
        0.1098,
        0.1098,
        0.1176,
        1.0
    ));

    // The pointer resting on it changes nothing.
    window.move_to(INSIDE.0, 8.0);
    flush_effects();

    assert_eq!(paint(&window).len(), 1);

    window.down(INSIDE.0, 8.0);

    flush_effects();

    let pressed = paint(&window);

    match &pressed[0] {
        Command::Layer(layer) => assert!(near(layer.opacity, 0.6), "{}", layer.opacity),
        other => panic!("a layer: {other:?}"),
    }

    let disabled = self::window(save(PlainButtonStyle).disabled(true));

    match &paint(&disabled)[0] {
        Command::Layer(layer) => assert!(near(layer.opacity, 0.4)),
        other => panic!("a layer: {other:?}"),
    }
}

#[test]
fn the_dark_plain_button_is_in_the_dark_foreground() {
    let view = save(PlainButtonStyle).environment::<ColorSchemeKey>(ColorScheme::Dark);
    let window = window(view);

    assert!(colour_is(
        text_colour(&paint(&window)),
        0.9490,
        0.9490,
        0.9686,
        1.0
    ));
}

#[test]
fn the_focus_ring_shows_for_tab_and_not_for_a_press() {
    let mut window = window(save(ProminentButtonStyle));

    window.click(INSIDE.0, INSIDE.1);

    flush_effects();

    assert_eq!(paint(&window).len(), 2, "no ring after a click");

    window.down(INSIDE.0, INSIDE.1);

    flush_effects();
    window.up(INSIDE.0, INSIDE.1);
    flush_effects();
    window.events.pointer_left();
    window.focus.focus(None, false, false);
    tab(&mut window);
    flush_effects();

    let commands = paint(&window);
    let ring = rect(commands.last().expect("the ring"));

    assert_eq!(commands.len(), 3);
    assert!(near(ring.rect.x, -5.0) && near(ring.rect.y, -5.0));
    assert!((ring.rect.width - 72.77).abs() < 0.02, "{:?}", ring.rect);
    assert!((ring.rect.height - 44.43).abs() < 0.02, "{:?}", ring.rect);
    // As far around the corners of 8 as around the edges.
    assert_eq!(ring.radii.top_left, 13.0);
    assert!(colour_is(ring.border, 0.0392, 0.5176, 1.0, 1.0));
    assert_eq!(ring.border_width, 2.0);
    assert!(colour_is(plain_colour(&ring.fill), 0.0, 0.0, 0.0, 0.0));
}

#[test]
fn the_ring_of_a_plain_button_is_around_the_label_and_follows_the_tint() {
    let blue = Color::new(0.0, 0.0, 1.0, 1.0);
    let mut window = window(save(PlainButtonStyle).tint(blue));

    tab(&mut window);

    flush_effects();

    let ring = rect(paint(&window).last().expect("the ring")).clone();

    assert!((ring.rect.width - 42.73).abs() < 0.02, "{:?}", ring.rect);
    assert!((ring.rect.height - 30.43).abs() < 0.02, "{:?}", ring.rect);
    assert_eq!(ring.border, blue);
}

#[test]
fn a_click_runs_the_action_once_and_only_when_released_over_the_button() {
    let clicks = Rc::new(Cell::new(0));
    let view = Button::new("Save", {
        let clicks = clicks.clone();

        move || clicks.set(clicks.get() + 1)
    })
    .into_view();
    let mut window = window(view);

    window.click(INSIDE.0, INSIDE.1);

    flush_effects();

    assert_eq!(clicks.get(), 1);

    // Pressed, taken away from the button and released there: no click, and it looks pressed
    // only while the pointer is over it.
    window.move_to(INSIDE.0, INSIDE.1);
    flush_effects();
    window.down(INSIDE.0, INSIDE.1);
    flush_effects();
    window.move_to(90.0, 90.0);
    flush_effects();

    assert!(
        colour_is(
            plain_colour(&rect(&paint(&window)[0]).fill),
            0.1833,
            0.5900,
            1.0,
            1.0
        ) || colour_is(
            plain_colour(&rect(&paint(&window)[0]).fill),
            0.0392,
            0.5176,
            1.0,
            1.0
        ),
        "not shown pressed"
    );

    window.up(90.0, 90.0);

    flush_effects();

    assert_eq!(clicks.get(), 1);

    // Back over it before the release: a click.
    window.down(INSIDE.0, INSIDE.1);
    flush_effects();
    window.move_to(90.0, 90.0);
    flush_effects();
    window.move_to(INSIDE.0, INSIDE.1);
    flush_effects();
    window.up(INSIDE.0, INSIDE.1);
    flush_effects();

    assert_eq!(clicks.get(), 2);
}

#[test]
fn only_the_left_button_presses_it() {
    let clicks = Rc::new(Cell::new(0));
    let view = Button::new("Save", {
        let clicks = clicks.clone();

        move || clicks.set(clicks.get() + 1)
    })
    .into_view();
    let mut window = window(view);

    window.move_to(INSIDE.0, INSIDE.1);

    flush_effects();
    window.button(
        PointerKind::Down,
        INSIDE.0,
        INSIDE.1,
        PointerButton::Right,
        1,
    );
    flush_effects();
    window.button(PointerKind::Up, INSIDE.0, INSIDE.1, PointerButton::Right, 1);
    flush_effects();

    assert_eq!(clicks.get(), 0);
    assert!(!window.events.consumed());
}

#[test]
fn enter_activates_on_press_and_space_on_release_and_neither_repeats() {
    let clicks = Rc::new(Cell::new(0));
    let view = Button::new("Save", {
        let clicks = clicks.clone();

        move || clicks.set(clicks.get() + 1)
    })
    .into_view();
    let mut window = window(view);

    tab(&mut window);

    flush_effects();

    window.key(KeyKind::Down, Key::Enter);

    flush_effects();

    assert_eq!(clicks.get(), 1);

    let mut repeat = elg_ui::KeyEvent::new(KeyKind::Down, Key::Enter);

    repeat.repeat = true;
    window.events.key(repeat);
    flush_effects();

    assert_eq!(clicks.get(), 1);

    window.key(KeyKind::Up, Key::Enter);

    flush_effects();

    assert_eq!(clicks.get(), 1);

    // Space looks pressed while held and runs the action when it comes up.
    window.key(KeyKind::Down, Key::Space);
    flush_effects();

    assert_eq!(clicks.get(), 1);
    assert!(colour_is(
        plain_colour(&rect(&paint(&window)[0]).fill),
        0.0314,
        0.4141,
        0.8,
        1.0
    ));

    window.key(KeyKind::Up, Key::Space);

    flush_effects();

    assert_eq!(clicks.get(), 2);
}

#[test]
fn space_held_when_focus_leaves_does_not_activate() {
    let clicks = Rc::new(Cell::new(0));
    let view = Button::new("Save", {
        let clicks = clicks.clone();

        move || clicks.set(clicks.get() + 1)
    })
    .into_view();
    let mut window = window(view);

    tab(&mut window);

    flush_effects();
    window.key(KeyKind::Down, Key::Space);
    flush_effects();
    window.focus.focus(None, false, false);
    window.key(KeyKind::Up, Key::Space);
    flush_effects();

    assert_eq!(clicks.get(), 0);
}

#[test]
fn a_disabled_button_takes_the_press_that_would_have_gone_behind_it_and_does_nothing() {
    let clicks = Rc::new(Cell::new(0));
    let behind = Rc::new(Cell::new(0));
    let view = Button::new("Save", {
        let clicks = clicks.clone();

        move || clicks.set(clicks.get() + 1)
    })
    .into_view()
    .disabled(true)
    .on_click({
        let behind = behind.clone();

        move |_| behind.set(behind.get() + 1)
    });
    let mut window = window(view);

    window.click(INSIDE.0, INSIDE.1);

    flush_effects();

    assert!(window.events.consumed());
    assert_eq!((clicks.get(), behind.get()), (0, 0));

    // And it takes no keys and no focus.
    tab(&mut window);
    flush_effects();
    window.key(KeyKind::Down, Key::Enter);
    flush_effects();

    assert_eq!(clicks.get(), 0);
    assert_eq!(window.focus.focused(), None);
}

#[test]
fn a_pressed_button_that_becomes_disabled_lets_go_of_the_pointer_and_of_focus() {
    let off = State::new(false);
    let mut window = window(
        Button::new("Save", || {})
            .into_view()
            .disabled(move || off.get()),
    );

    tab(&mut window);

    flush_effects();

    assert!(window.focus.focused().is_some());

    window.move_to(INSIDE.0, INSIDE.1);

    flush_effects();
    window.down(INSIDE.0, INSIDE.1);
    flush_effects();

    off.set(true);
    window.frame();

    assert_eq!(window.focus.focused(), None);
    // The press is over: nothing looks pressed, and the faint fill is shown.
    assert!(colour_is(
        plain_colour(&rect(&paint(&window)[0]).fill),
        0.0392,
        0.5176,
        1.0,
        0.4
    ));
}

#[test]
fn the_highlight_follows_the_pointer_at_once_whatever_the_hover_delay() {
    use elg_ui::HoverDelay;

    let hovered = Rc::new(RefCell::new(Vec::new()));

    struct Recording(Rc<RefCell<Vec<bool>>>);

    impl ButtonStyle for Recording {
        fn make_body(&self, button: elg_ui::ButtonConfiguration) -> View {
            let seen = self.0.clone();
            let state = button.clone();

            elg_reactive::effect(move || seen.borrow_mut().push(state.is_hovered()));

            button.label()
        }
    }

    let view = Button::new("Save", || {})
        .into_view()
        .button_style(Recording(hovered.clone()))
        .hover_delay(HoverDelay {
            enter: 60.0,
            exit: 60.0,
        });
    let mut window = window(view);

    window.move_to(INSIDE.0, INSIDE.1);

    flush_effects();
    flush_effects();
    window.move_to(90.0, 90.0);
    flush_effects();
    flush_effects();

    assert_eq!(*hovered.borrow(), [false, true, false]);
}

#[test]
fn the_button_is_hit_over_its_whole_frame_and_what_is_inside_never_sees_the_press() {
    let inner = Rc::new(Cell::new(0));
    let clicks = Rc::new(Cell::new(0));
    let view = Button::new(
        elg_ui::Text::new("Save").into_view().on_click({
            let inner = inner.clone();

            move |_| inner.set(inner.get() + 1)
        }),
        {
            let clicks = clicks.clone();

            move || clicks.set(clicks.get() + 1)
        },
    )
    .into_view();
    let mut window = window(view);

    // In the padding, where the style draws only its fill.
    assert!(!window.path_at(2.0, 2.0).is_empty());

    window.click(2.0, 2.0);

    flush_effects();
    window.click(INSIDE.0 + 10.0, 17.0);
    flush_effects();

    assert_eq!((clicks.get(), inner.get()), (2, 0));
    assert!(window.path_at(80.0, 5.0).is_empty());
}

#[test]
fn a_custom_style_is_made_once_and_sees_the_state_through_reactive_reads() {
    let made = Rc::new(Cell::new(0));

    struct Counting(Rc<Cell<i32>>);

    impl ButtonStyle for Counting {
        fn make_body(&self, button: elg_ui::ButtonConfiguration) -> View {
            self.0.set(self.0.get() + 1);

            let state = button.clone();

            button.label().foreground_style_for_test(state)
        }
    }

    trait ForegroundForTest: IntoView + Sized {
        fn foreground_style_for_test(self, state: elg_ui::ButtonConfiguration) -> View {
            use elg_ui::FontExt;

            self.foreground_style(elg_ui::Prop::from_fn(move || {
                if state.is_pressed() {
                    Color::new(1.0, 0.0, 0.0, 1.0)
                } else {
                    Color::new(0.0, 0.0, 1.0, 1.0)
                }
            }))
        }
    }

    impl<V: IntoView> ForegroundForTest for V {}

    let mut window = window(
        Button::new("Save", || {})
            .into_view()
            .button_style(Counting(made.clone())),
    );

    assert!(colour_is(text_colour(&paint(&window)), 0.0, 0.0, 1.0, 1.0));

    window.move_to(INSIDE.0, 8.0);

    flush_effects();
    window.down(INSIDE.0, 8.0);
    flush_effects();

    assert!(colour_is(text_colour(&paint(&window)), 1.0, 0.0, 0.0, 1.0));
    assert_eq!(made.get(), 1);
}

#[test]
fn the_style_is_the_one_of_the_environment_where_the_button_is_and_the_nearest_wins() {
    let view = elg_ui::VStack::new()
        .child(save(PlainButtonStyle))
        .child(Button::new("Save", || {}))
        .button_style(BorderedButtonStyle);
    let window = window(view);
    let rects = paint(&window)
        .iter()
        .filter(|command| matches!(command, Command::Rect(_)))
        .count();

    // The first button is plain, and the second is bordered: a fill and an outline.
    assert_eq!(rects, 2);
}

#[test]
fn a_title_that_follows_state_is_a_label_that_follows_it() {
    let title = State::new("Save".to_owned());
    let window = window(
        Button::new(title, || {})
            .into_view()
            .button_style(PlainButtonStyle),
    );
    let before = window.tree.frame(window.root).expect("placed").width;

    title.set("Save everything".to_owned());
    flush_effects();
    window.tree.size_that_fits(
        window.root,
        elg_geometry::ProposedSize {
            width: Some(100.0),
            height: Some(100.0),
        },
    );

    let after = window.tree.size_that_fits(
        window.root,
        elg_geometry::ProposedSize {
            width: Some(300.0),
            height: Some(100.0),
        },
    );

    assert!(after.width > before);
}

#[test]
fn a_disabled_button_does_not_look_pressed_when_it_is_pressed() {
    let seen = Rc::new(RefCell::new(Vec::new()));

    struct Recording(Rc<RefCell<Vec<bool>>>);

    impl ButtonStyle for Recording {
        fn make_body(&self, button: elg_ui::ButtonConfiguration) -> View {
            let seen = self.0.clone();
            let state = button.clone();

            elg_reactive::effect(move || seen.borrow_mut().push(state.is_pressed()));

            button.label()
        }
    }

    let mut window = window(
        Button::new("Save", || {})
            .into_view()
            .button_style(Recording(seen.clone()))
            .disabled(true),
    );

    window.move_to(INSIDE.0, INSIDE.1);
    flush_effects();
    window.down(INSIDE.0, INSIDE.1);
    flush_effects();

    assert_eq!(*seen.borrow(), [false]);
}

#[test]
fn a_translucent_tint_is_pressed_by_darkening_what_it_is_made_of() {
    let tint = Color::new(1.0, 0.5, 0.0, 0.5);
    let mut window = window(save(ProminentButtonStyle).tint(tint));

    window.move_to(INSIDE.0, INSIDE.1);
    window.down(INSIDE.0, INSIDE.1);
    flush_effects();

    // Black at 0.2 over the tint: alpha 0.2 + 0.5 * 0.8 = 0.6, and each channel is what the tint
    // contributes of it.
    let fill = plain_colour(&rect(&paint(&window)[0]).fill);

    assert!(
        colour_is(fill, 1.0 * 0.4 / 0.6, 0.5 * 0.4 / 0.6, 0.0, 0.6),
        "{fill:?}"
    );
}

#[test]
fn what_a_button_reads_of_its_size_and_ring_comes_from_the_tokens_where_it_is() {
    use elg_ui::{TokenSet, TokensExt};

    let set = TokenSet::new()
        .length("classic.radius.button", 20.0)
        .length("classic.padding.button.x", 20.0)
        .length("classic.padding.button.y", 10.0)
        .length("classic.focus_ring.gap", 6.0)
        .length("classic.focus_ring.width", 3.0)
        .length("classic.border.button", 4.0);
    let mut window = window(save(BorderedButtonStyle).tokens(set));
    let size = window.tree.frame(window.root).expect("placed").size();

    // 34.77 by 20.43 and the padding that the tokens say.
    assert!((size.width - 74.77).abs() < 0.02, "{size:?}");
    assert!((size.height - 40.43).abs() < 0.02, "{size:?}");

    tab(&mut window);

    let commands = paint(&window);

    assert_eq!(rect(&commands[0]).radii.top_left, 20.0);
    assert_eq!(rect(&commands[2]).border_width, 4.0);

    let ring = rect(commands.last().expect("the ring"));

    assert_eq!(ring.border_width, 3.0);
    assert_eq!(ring.rect.x, -9.0);
    assert_eq!(ring.radii.top_left, 29.0);
}

#[test]
fn a_disabled_bordered_button_does_not_darken_under_the_pointer() {
    let mut window = window(save(BorderedButtonStyle).disabled(true));

    window.move_to(INSIDE.0, INSIDE.1);
    flush_effects();

    assert!(colour_is(
        plain_colour(&rect(&paint(&window)[0]).fill),
        0.9255,
        0.9255,
        0.9373,
        1.0
    ));
}

#[test]
fn a_press_of_the_pointer_while_space_is_held_is_the_one_that_activates() {
    let clicks = Rc::new(Cell::new(0));
    let view = Button::new("Save", {
        let clicks = clicks.clone();

        move || clicks.set(clicks.get() + 1)
    })
    .into_view();
    let mut window = window(view);

    tab(&mut window);
    window.key(KeyKind::Down, Key::Space);
    window.click(INSIDE.0, INSIDE.1);

    assert_eq!(clicks.get(), 1);

    window.key(KeyKind::Up, Key::Space);

    assert_eq!(clicks.get(), 1, "the held key was given up");
}

#[test]
fn in_the_default_theme_the_accent_and_the_text_are_those_of_the_design() {
    let mut window = Window::fill(save(ProminentButtonStyle));
    let commands = paint(&window);

    // The accent is #0066FF in the design, and the text on it stays white.
    assert!(colour_is(
        plain_colour(&rect(&commands[0]).fill),
        0.0,
        0.4,
        1.0,
        1.0
    ));
    assert!(colour_is(text_colour(&commands), 1.0, 1.0, 1.0, 1.0));

    // The ring is the tint, and so is the label of a bordered button.
    let mut bordered = Window::fill(save(BorderedButtonStyle));

    tab(&mut bordered);

    let commands = paint(&bordered);

    assert!(colour_is(text_colour(&commands), 0.0, 0.4, 1.0, 1.0));
    assert!(colour_is(
        rect(commands.last().expect("the ring")).border,
        0.0,
        0.4,
        1.0,
        1.0
    ));

    // The plain label is in the text colour of the design: black.
    let plain = Window::fill(save(PlainButtonStyle));

    assert!(colour_is(text_colour(&paint(&plain)), 0.0, 0.0, 0.0, 1.0));

    tab(&mut window);
}

#[test]
fn a_button_runs_an_action_that_changes_what_it_captured_each_time_it_is_pressed() {
    let mut count = State::new(0);
    let mut seen = Vec::new();
    let log = Rc::new(RefCell::new(Vec::new()));
    let kept = log.clone();
    let mut window = Window::fill(
        Button::new("+", move || {
            seen.push(1);
            count += seen.len() as i32;
            kept.borrow_mut().push(count.peek());
        })
        .into_view(),
    );

    window.click(5.0, 5.0);
    window.click(5.0, 5.0);
    window.click(5.0, 5.0);

    // The action keeps its own list, and the state is shared with the caller's copy.
    assert_eq!(*log.borrow(), [1, 3, 6]);
}

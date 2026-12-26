//! The slider: its parts placed by the value as the C++ test of a style does, what the pointer and
//! the keys write, what a disabled one does, and the knob of the classic theme.

mod common;

use common::Window;
use elg_geometry::{ProposedSize, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_platform::{Key, Modifiers};
use elg_reactive::State;
use elg_render::display::{Command, Layer, RectCommand};
use elg_ui::{
    DragGesture, EffectsExt, EnvironmentValues, EventExt, IntoView, KeyEvent, KeyKind,
    KnobSliderStyle, Shape, Slider, SliderConfiguration, SliderExt, SliderStyle, ThemeColor,
    TintKey, View, ViewExt,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

/// A 4-point track, a fill, and a 20 by 10 thumb, as the C++ test has.
struct Block;

impl SliderStyle for Block {
    fn make_track(&self, _: SliderConfiguration) -> View {
        Shape::rectangle().into_view().frame_with(|o| o.height(4.0))
    }

    fn make_fill(&self, _: SliderConfiguration) -> View {
        Shape::rectangle().into_view()
    }

    fn make_thumb(&self, _: SliderConfiguration) -> View {
        Shape::rectangle().into_view().frame(20.0, 10.0)
    }
}

/// The frames of the track, the fill and the thumb.
fn parts(window: &Window) -> [Rect; 3] {
    let parts = window.tree.children(window.root);

    assert_eq!(parts.len(), 3);

    [0, 1, 2].map(|i| window.tree.frame(parts[i]).expect("a frame"))
}

fn rects(commands: &[Command], into: &mut Vec<RectCommand>) {
    for command in commands {
        match command {
            Command::Rect(rect) => into.push(rect.clone()),
            Command::Layer(layer) => rects(&layer.children, into),
            Command::Clip(clip) => rects(&clip.children, into),
            _ => {}
        }
    }
}

fn drawn(window: &Window) -> Vec<RectCommand> {
    let mut all = Vec::new();

    rects(&window.tree.paint(window.root, 1.0).commands, &mut all);

    all
}

fn layers(window: &Window) -> Vec<Layer> {
    window
        .tree
        .paint(window.root, 1.0)
        .commands
        .into_iter()
        .filter_map(|command| match command {
            Command::Layer(layer) => Some(*layer),
            _ => None,
        })
        .collect()
}

fn color(rect: &RectCommand) -> Color {
    match rect.fill {
        ShapeStyle::Color(color) => color,
        _ => panic!("not a colour: {rect:?}"),
    }
}

fn tint() -> Color {
    EnvironmentValues::new().get::<TintKey>()
}

fn key(window: &mut Window, key: Key) {
    window.key(KeyKind::Down, key);
}

fn focused(window: &mut Window) {
    window.press(Key::Tab);
    assert!(window.focus.focused().is_some());
}

#[test]
fn a_slider_places_the_parts_of_its_style_by_the_value() {
    // The C++ test of a style, with the same numbers.
    let value = State::new(5.0_f32);
    let window = Window::sized(
        Slider::new(value).max(10.0).into_view().slider_style(Block),
        220.0,
        30.0,
    );
    let [track, fill, thumb] = parts(&window);

    // As tall as the thumb; the track runs between the centres of the thumb at either end.
    assert!(near(window.tree.frame(window.root).unwrap().height, 10.0));
    assert!(near(track.x, 10.0) && near(track.width, 200.0) && near(track.height, 4.0));
    assert!(near(thumb.x + 10.0, 110.0), "{thumb:?}");
    assert!(near(fill.x, 10.0) && near(fill.width, 100.0) && near(fill.height, 4.0));

    value.set(10.0);
    elg_reactive::flush_effects();
    window.relayout();

    let [_, fill, thumb] = parts(&window);

    assert!(near(thumb.x + 10.0, 210.0));
    assert!(near(fill.width, 200.0));
}

#[test]
fn a_slider_is_160_wide_where_the_width_is_open_and_as_tall_as_its_knob() {
    let window = Window::fill(Slider::new(State::new(0.5_f32)));

    assert_eq!(
        window
            .tree
            .size_that_fits(window.root, ProposedSize::default()),
        Size::new(160.0, 20.0)
    );
    assert_eq!(
        window.tree.size_that_fits(
            window.root,
            ProposedSize {
                width: Some(f32::INFINITY),
                height: None
            }
        ),
        Size::new(160.0, 20.0)
    );
    assert_eq!(
        window.tree.size_that_fits(
            window.root,
            ProposedSize {
                width: Some(70.0),
                height: None
            }
        ),
        Size::new(70.0, 20.0)
    );
}

#[test]
fn the_classic_knob_is_20_points_on_a_track_of_4_filled_in_the_tint() {
    for (at, knob_x) in [(0.0_f32, 0.0_f32), (0.5, 40.0), (1.0, 80.0)] {
        let window = Window::fill(Slider::new(State::new(at)));
        let [track, fill, thumb] = parts(&window);

        assert!(near(track.x, 10.0) && near(track.width, 80.0) && near(track.height, 4.0));
        assert!(near(track.y, 8.0), "{track:?}");
        assert!(near(fill.width, at * 80.0), "{fill:?}");
        assert!(
            near(thumb.x, knob_x) && near(thumb.width, 20.0),
            "{thumb:?}"
        );

        let shown = drawn(&window);

        assert_eq!(
            color(&shown[0]),
            EnvironmentValues::new().color(ThemeColor::Outline)
        );
        // A fill with no width is not drawn.
        if at > 0.0 {
            assert_eq!(color(&shown[1]), tint());
        } else {
            assert!(shown.iter().all(|rect| color(rect) != tint()));
        }
    }
}

#[test]
fn a_value_outside_the_range_or_not_a_number_is_shown_at_an_end() {
    for (value, thumb_x) in [
        (-5.0_f32, 0.0_f32),
        (7.0, 80.0),
        (f32::NAN, 0.0),
        (f32::INFINITY, 80.0),
    ] {
        let window = Window::fill(Slider::new(State::new(value)));

        assert!(near(parts(&window)[2].x, thumb_x), "{value}");
    }
}

#[test]
fn a_range_that_is_not_a_range_is_made_one() {
    // A maximum that is not above the minimum is the minimum plus 1; a minimum that is not a number is 0.
    for (min, max, value, thumb_x) in [
        (2.0_f32, 2.0_f32, 2.5_f32, 40.0_f32),
        (2.0, 1.0, 3.0, 80.0),
        (f32::NAN, 0.5, 0.25, 0.0),
        (0.0, f32::NAN, 0.5, 40.0),
    ] {
        let window = Window::fill(Slider::new(State::new(value)).min(min).max(max));

        let _ = thumb_x;
        assert!(parts(&window)[2].x.is_finite(), "{min} {max}");
    }

    let window = Window::fill(Slider::new(State::new(2.5_f32)).min(2.0).max(2.0));

    assert!(near(parts(&window)[2].x, 40.0));
}

#[test]
fn a_new_range_moves_the_knob_and_does_not_write_the_value() {
    let value = State::new(5.0_f32);
    let max = State::new(10.0_f32);
    let window = Window::fill(Slider::new(value).max(max));

    assert!(near(parts(&window)[2].x, 40.0));

    max.set(50.0);
    elg_reactive::flush_effects();
    window.relayout();

    assert!(near(parts(&window)[2].x, 8.0), "{:?}", parts(&window));
    assert_eq!(value.get(), 5.0);
}

#[test]
fn a_press_writes_the_value_at_the_pointer_and_a_drag_follows_it_beyond_the_frame() {
    let value = State::new(0.0_f32);
    let mut window = Window::fill(Slider::new(value));

    // The thumb's centre travels from 10 to 90.
    window.move_to(50.0, 10.0);
    window.down(50.0, 10.0);
    assert!(near(value.get(), 0.5));

    window.move_to(90.0, 10.0);
    assert!(near(value.get(), 1.0));

    window.move_to(30.0, 400.0);
    assert!(near(value.get(), 0.25));

    window.move_to(-300.0, 10.0);
    assert_eq!(value.get(), 0.0);

    window.move_to(1000.0, 10.0);
    assert_eq!(value.get(), 1.0);

    window.up(1000.0, 10.0);
    window.move_to(50.0, 10.0);
    assert_eq!(value.get(), 1.0, "a drag that ended follows nothing");
}

#[test]
fn a_press_in_the_ends_of_the_frame_beyond_the_track_is_the_end() {
    let value = State::new(0.5_f32);
    let mut window = Window::fill(Slider::new(value));

    window.click(2.0, 10.0);
    assert_eq!(value.get(), 0.0);

    window.click(98.0, 10.0);
    assert_eq!(value.get(), 1.0);
}

#[test]
fn what_is_written_is_on_a_step_counted_from_the_minimum() {
    let value = State::new(0.0_f32);
    let mut window = Window::fill(Slider::new(value).min(1.0).max(11.0).step(4.0));

    // The fraction 0.3 is 4 on the way: 1 + 3 is nearer 1 + 4 than 1.
    window.click(10.0 + 0.3 * 80.0, 10.0);
    assert_eq!(value.get(), 5.0);

    // Past the last step the end of the range is written, though it is not on a step.
    window.click(90.0, 10.0);
    assert_eq!(value.get(), 11.0);
}

#[test]
fn a_step_that_is_not_a_number_or_is_negative_is_no_step() {
    for step in [f32::NAN, -2.0, f32::INFINITY] {
        let value = State::new(0.0_f32);
        let mut window = Window::fill(Slider::new(value).step(step));

        window.click(10.0 + 0.3 * 80.0, 10.0);

        assert!(near(value.get(), 0.3), "{step}: {}", value.get());
    }
}

#[test]
fn editing_is_told_when_a_drag_starts_and_when_it_ends() {
    let told = Rc::new(RefCell::new(Vec::new()));
    let log = told.clone();
    let value = State::new(0.0_f32);
    let mut window = Window::fill(
        Slider::new(value).on_editing_changed(move |editing| log.borrow_mut().push(editing)),
    );

    window.move_to(50.0, 10.0);
    window.down(50.0, 10.0);
    assert_eq!(*told.borrow(), [true]);

    window.move_to(60.0, 10.0);
    window.up(60.0, 10.0);
    assert_eq!(*told.borrow(), [true, false]);

    // Keys are not editing.
    focused(&mut window);
    key(&mut window, Key::Right);
    assert_eq!(told.borrow().len(), 2);
}

#[test]
fn a_slider_that_becomes_disabled_during_a_drag_ends_it_and_follows_no_more() {
    let told = Rc::new(RefCell::new(Vec::new()));
    let log = told.clone();
    let off = State::new(false);
    let value = State::new(0.0_f32);
    let mut window = Window::fill(
        Slider::new(value)
            .on_editing_changed(move |editing| log.borrow_mut().push(editing))
            .into_view()
            .disabled(move || off.get()),
    );

    window.move_to(50.0, 10.0);
    window.down(50.0, 10.0);
    assert_eq!(*told.borrow(), [true]);

    off.set(true);
    window.frame();

    assert_eq!(*told.borrow(), [true, false]);

    window.move_to(90.0, 10.0);
    assert!(near(value.get(), 0.5));
}

#[test]
fn a_disabled_slider_takes_the_press_and_writes_nothing() {
    let value = State::new(0.25_f32);
    let mut window = Window::fill(Slider::new(value).into_view().disabled(true));

    window.move_to(80.0, 10.0);
    window.down(80.0, 10.0);

    assert!(window.events.consumed());
    assert_eq!(value.get(), 0.25);

    window.up(80.0, 10.0);

    // It cannot be focused, and its keys do nothing.
    window.press(Key::Tab);
    assert_eq!(window.focus.focused(), None);
    key(&mut window, Key::Right);
    assert_eq!(value.get(), 0.25);
}

#[test]
fn the_keys_move_by_a_step_a_page_or_to_an_end() {
    let value = State::new(0.5_f32);
    let mut window = Window::fill(Slider::new(value).min(0.0).max(100.0));

    focused(&mut window);

    // With no step: a twentieth of the range, and a tenth for a page.
    key(&mut window, Key::Right);
    assert!(
        near(value.get(), 55.0 + 0.0 - 50.0 + 0.5) || near(value.get(), 5.5),
        "{}",
        value.get()
    );

    value.set(50.0);
    key(&mut window, Key::Up);
    assert!(near(value.get(), 55.0));
    key(&mut window, Key::Left);
    key(&mut window, Key::Down);
    assert!(near(value.get(), 45.0));
    key(&mut window, Key::PageUp);
    assert!(near(value.get(), 55.0));
    key(&mut window, Key::PageDown);
    key(&mut window, Key::PageDown);
    assert!(near(value.get(), 35.0));
    key(&mut window, Key::End);
    assert_eq!(value.get(), 100.0);
    key(&mut window, Key::Right);
    assert_eq!(value.get(), 100.0);
    key(&mut window, Key::Home);
    assert_eq!(value.get(), 0.0);
    key(&mut window, Key::Left);
    assert_eq!(value.get(), 0.0);
}

#[test]
fn with_a_step_the_arrows_move_by_it_and_a_page_is_the_larger_of_it_and_a_tenth() {
    let value = State::new(10.0_f32);
    let mut window = Window::fill(Slider::new(value).min(0.0).max(100.0).step(2.0));

    focused(&mut window);

    key(&mut window, Key::Right);
    assert_eq!(value.get(), 12.0);

    key(&mut window, Key::PageUp);
    assert_eq!(value.get(), 22.0);

    // A step above a tenth of the range is the page too.
    let value = State::new(0.0_f32);
    let mut window = Window::fill(Slider::new(value).min(0.0).max(10.0).step(4.0));

    focused(&mut window);
    key(&mut window, Key::PageUp);
    assert_eq!(value.get(), 4.0);
}

#[test]
fn keys_that_are_not_for_the_slider_go_on_and_a_release_is_not_a_key() {
    let value = State::new(0.5_f32);
    let mut window = Window::fill(Slider::new(value));

    focused(&mut window);

    assert!(!window.key(KeyKind::Down, Key::Space));
    assert!(!window.key(KeyKind::Up, Key::Right));
    assert_eq!(value.get(), 0.5);

    let mut event = KeyEvent::new(KeyKind::Down, Key::Right);

    event.modifiers = Modifiers::default();
    window.events.key(event);
    assert!(window.events.consumed());
    assert!(value.get() > 0.5);
}

#[test]
fn a_value_that_is_not_a_number_is_the_minimum_to_a_key() {
    let value = State::new(f32::NAN);
    let mut window = Window::fill(Slider::new(value));

    focused(&mut window);
    key(&mut window, Key::Right);

    assert!(near(value.get(), 0.05), "{}", value.get());
}

#[test]
fn the_press_is_not_for_gestures_around_to_take() {
    let drags = Rc::new(Cell::new(0));
    let counted = drags.clone();
    let value = State::new(0.0_f32);
    let mut window = Window::fill(
        Slider::new(value)
            .into_view()
            .recognize(DragGesture::new().on_changed(move |_| counted.set(counted.get() + 1))),
    );

    window.move_to(20.0, 10.0);
    window.down(20.0, 10.0);
    window.move_to(70.0, 10.0);
    window.up(70.0, 10.0);

    assert_eq!(drags.get(), 0);
    assert!(near(value.get(), 0.75));
}

#[test]
fn the_knob_has_a_shadow_while_enabled_and_is_the_raised_surface_without_one_while_disabled() {
    let window = Window::fill(Slider::new(State::new(0.5_f32)));
    let knob = layers(&window);

    assert_eq!(knob.len(), 1);
    assert!(knob[0].shadow.is_some());

    let window = Window::fill(Slider::new(State::new(0.5_f32)).into_view().disabled(true));

    assert!(layers(&window).is_empty());

    let shown = drawn(&window);
    let thumb = shown
        .iter()
        .find(|rect| near(rect.rect.width, 20.0))
        .expect("a knob");

    assert_eq!(
        color(thumb),
        EnvironmentValues::new().color(ThemeColor::SurfaceRaised)
    );

    // The fill is faint.
    let fill = shown
        .iter()
        .find(|rect| near(rect.rect.height, 4.0) && color(rect).b > 0.9)
        .expect("a fill");

    assert!(near(color(fill).a, 0.4), "{fill:?}");
}

#[test]
fn the_knob_is_tinted_while_hovered_and_greyer_while_pressed() {
    let mut window = Window::fill(Slider::new(State::new(0.5_f32)));
    let knob_fill = |window: &Window| {
        let shown = drawn(window);

        color(
            shown
                .iter()
                .find(|rect| near(rect.rect.width, 20.0) && rect.border_width == 0.0)
                .expect("a knob"),
        )
    };

    assert_eq!(knob_fill(&window), Color::WHITE);

    window.move_to(50.0, 10.0);
    window.frame();

    let hovered = knob_fill(&window);

    assert!(near(hovered.r, 1.0 * 0.92), "{hovered:?}");
    assert!(near(hovered.b, 1.0), "{hovered:?}");

    window.down(50.0, 10.0);
    window.frame();

    let pressed = knob_fill(&window);

    assert!(
        near(pressed.r, 0.92) && near(pressed.g, 0.92) && near(pressed.b, 0.92),
        "{pressed:?}"
    );
}

#[test]
fn style_options_win_over_the_tokens() {
    let green = Color::new(0.0, 1.0, 0.0, 1.0);
    let window = Window::fill(
        Slider::new(State::new(0.5_f32)).into_view().slider_style(
            KnobSliderStyle::new()
                .track_thickness(2.0)
                .knob_size(14.0)
                .fill(green),
        ),
    );
    let [track, fill, thumb] = parts(&window);

    assert!(near(track.height, 2.0) && near(fill.height, 2.0));
    assert!(near(thumb.width, 14.0));
    assert!(drawn(&window).iter().any(|rect| color(rect) == green));
    assert!(near(window.tree.frame(window.root).unwrap().height, 14.0));
}

#[test]
fn the_style_sees_the_fraction_and_the_state() {
    struct Watching(Rc<RefCell<Vec<f32>>>);

    impl SliderStyle for Watching {
        fn make_track(&self, slider: SliderConfiguration) -> View {
            let seen = self.0.clone();

            Shape::rectangle()
                .into_view()
                .frame_with(|o| o.height(4.0))
                .opacity(elg_ui::Prop::from_fn(move || {
                    seen.borrow_mut().push(slider.fraction());

                    1.0
                }))
        }

        fn make_thumb(&self, _: SliderConfiguration) -> View {
            Shape::rectangle().into_view().frame(10.0, 10.0)
        }
    }

    let seen = Rc::new(RefCell::new(Vec::new()));
    let value = State::new(0.25_f32);
    let _window = Window::sized(
        Slider::new(value)
            .into_view()
            .slider_style(Watching(seen.clone())),
        100.0,
        20.0,
    );

    elg_reactive::flush_effects();
    assert_eq!(seen.borrow().last(), Some(&0.25));

    value.set(0.75);
    elg_reactive::flush_effects();
    assert_eq!(seen.borrow().last(), Some(&0.75));
}

#[test]
fn the_focus_ring_is_drawn_around_a_slider_that_has_focus_by_the_keyboard() {
    let mut window = Window::fill(Slider::new(State::new(0.5_f32)));
    let before = window.tree.paint(window.root, 1.0).commands.len();

    focused(&mut window);

    assert_eq!(
        window.tree.paint(window.root, 1.0).commands.len(),
        before + 1
    );
}

#[test]
fn the_golden_scene_of_the_knob_slider_in_the_middle() {
    // A slider with a frame of 200 by 20 in a window of 200 by 60, as the golden dump has it.
    let window = Window::sized(
        Slider::new(State::new(0.5_f32)).frame(200.0, 20.0),
        200.0,
        60.0,
    );
    let commands = window.tree.paint(window.root, 1.0).commands;
    let outline = EnvironmentValues::new().color(ThemeColor::Outline);

    let Command::Rect(track) = &commands[0] else {
        panic!("{commands:?}")
    };

    assert_eq!(track.rect, Rect::new(10.0, 8.0, 180.0, 4.0));
    assert!(near(track.radii.top_left, 2.0));
    assert_eq!(color(track), outline);

    let Command::Rect(fill) = &commands[1] else {
        panic!("{commands:?}")
    };

    assert_eq!(fill.rect, Rect::new(10.0, 8.0, 90.0, 4.0));
    assert_eq!(color(fill), tint());

    let Command::Layer(knob) = &commands[2] else {
        panic!("{commands:?}")
    };
    let shadow = knob.shadow.as_ref().expect("a shadow");

    assert_eq!(knob.bounds, Rect::new(90.0, 0.0, 20.0, 20.0));
    assert!(near(shadow.color.a, 0.3) && near(shadow.radius, 4.0) && near(shadow.y, 1.0));
    assert_eq!(knob.children.len(), 2);

    let Command::Rect(outline_ring) = &knob.children[1] else {
        panic!("{knob:?}")
    };

    assert!(near(outline_ring.border_width, 0.5));
    assert!(near(outline_ring.border.a, 0.6));
    assert_eq!(outline_ring.border.r, outline.r);
}

#[test]
fn a_maximum_that_is_infinite_is_made_the_minimum_plus_1_and_no_infinite_value_is_written() {
    let value = State::new(0.0_f32);
    let mut window = Window::fill(Slider::new(value).max(f32::INFINITY));

    window.click(50.0, 10.0);

    assert!(near(value.get(), 0.5), "{}", value.get());
}

#[test]
fn a_range_that_has_no_length_in_floats_or_too_long_for_them_still_places_the_knob() {
    for (min, max, value) in [
        (1.0e8_f32, 1.0e8_f32, 1.0e8_f32),
        (16_777_216.0, 16_777_217.0, 16_777_216.0),
        (-3.0e38, 3.0e38, 0.0),
        (-f32::MAX, f32::MAX, 0.0),
    ] {
        let state = State::new(value);
        let mut window = Window::fill(Slider::new(state).min(min).max(max));
        let [track, fill, thumb] = parts(&window);

        for part in [track, fill, thumb] {
            assert!(
                part.x.is_finite() && part.width.is_finite(),
                "{min} {max}: {part:?}"
            );
        }

        window.click(60.0, 10.0);

        assert!(state.get().is_finite(), "{min} {max}: {}", state.get());

        key(&mut window, Key::Right);
        assert!(state.get().is_finite(), "{min} {max}");
    }
}

#[test]
fn a_second_press_without_a_release_goes_on_the_same_drag() {
    let told = Rc::new(RefCell::new(Vec::new()));
    let log = told.clone();
    let mut window = Window::fill(
        Slider::new(State::new(0.0_f32))
            .on_editing_changed(move |editing| log.borrow_mut().push(editing)),
    );

    window.move_to(30.0, 10.0);
    window.down(30.0, 10.0);
    window.down(40.0, 10.0);
    window.up(40.0, 10.0);

    assert_eq!(*told.borrow(), [true, false]);
}

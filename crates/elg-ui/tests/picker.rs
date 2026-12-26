//! The picker: the segmented style with the sizes of the C++ golden dump, what choosing does, and
//! what a style of its own is given.

mod common;

use common::Window;
use elg_geometry::{Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_platform::Key;
use elg_reactive::State;
use elg_render::display::{Command, GlyphRun, RectCommand};
use elg_ui::{
    Button, EnvironmentValues, EventExt, IntoView, KeyKind, Picker, PickerConfiguration, PickerExt,
    PickerStyle, SegmentedPickerStyle, Text, ThemeColor, View,
};
use std::cell::RefCell;
use std::rc::Rc;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

fn day_week_month(selection: &State<i32>) -> Picker<i32> {
    Picker::new(*selection, [(0, "Day"), (1, "Week"), (2, "Month")])
}

fn window(selection: &State<i32>) -> Window {
    Window::sized(day_week_month(selection), 200.0, 60.0)
}

fn rects(window: &Window) -> Vec<RectCommand> {
    window
        .tree
        .paint(window.root, 1.0)
        .commands
        .into_iter()
        .filter_map(|command| match command {
            Command::Rect(rect) => Some(rect),
            _ => None,
        })
        .collect()
}

fn glyphs(window: &Window) -> Vec<GlyphRun> {
    window
        .tree
        .paint(window.root, 1.0)
        .commands
        .into_iter()
        .filter_map(|command| match command {
            Command::Glyphs(run) => Some(run),
            _ => None,
        })
        .collect()
}

fn fill(rect: &RectCommand) -> Color {
    match rect.fill {
        ShapeStyle::Color(color) => color,
        _ => panic!("not a colour: {rect:?}"),
    }
}

fn role(token: ThemeColor) -> Color {
    EnvironmentValues::new().color(token)
}

fn close(a: Color, b: Color) -> bool {
    near(a.r, b.r) && near(a.g, b.g) && near(a.b, b.b) && near(a.a, b.a)
}

#[test]
fn the_segments_share_the_width_in_a_rounded_track_as_in_the_golden_dump() {
    let selection = State::new(1);
    let window = window(&selection);
    let shown = rects(&window);

    assert_eq!(shown.len(), 4);

    // The track: the width offered, padding 2 and a segment high, the outline colour.
    assert_eq!(shown[0].rect, Rect::new(0.0, 0.0, 200.0, 31.706));
    assert!(near(shown[0].radii.top_left, 8.0));
    assert!(close(fill(&shown[0]), role(ThemeColor::Outline)));

    // Three of 64, with 2 between: (200 - 2 * 2 - 2 * 2) / 3.
    for (rect, x) in shown[1..].iter().zip([2.0, 68.0, 134.0]) {
        assert_eq!(rect.rect, Rect::new(x, 2.0, 64.0, 27.706));
        assert!(near(rect.radii.top_left, 6.0));
    }
}

#[test]
fn the_chosen_segment_is_raised_and_its_label_primary_the_others_clear_and_secondary() {
    let selection = State::new(1);
    let window = window(&selection);
    let shown = rects(&window);

    assert_eq!(fill(&shown[1]), Color::CLEAR);
    assert!(close(fill(&shown[2]), role(ThemeColor::SurfaceRaised)));
    assert_eq!(fill(&shown[3]), Color::CLEAR);

    let labels = glyphs(&window);

    assert_eq!(labels.len(), 3);
    assert!(close(
        labels[0].solid_color().unwrap(),
        role(ThemeColor::Secondary)
    ));
    assert!(close(
        labels[1].solid_color().unwrap(),
        role(ThemeColor::Primary)
    ));
    assert!(close(
        labels[2].solid_color().unwrap(),
        role(ThemeColor::Secondary)
    ));
    assert!(labels.iter().all(|label| near(label.size, 13.0)));
}

#[test]
fn a_value_that_matches_no_option_raises_none_and_the_first_of_equal_options_wins() {
    let none = State::new(7);

    assert!(
        rects(&window(&none))[1..]
            .iter()
            .all(|rect| fill(rect) == Color::CLEAR)
    );

    let twice = State::new(1);
    let window = Window::sized(
        Picker::new(twice, [(1, "A"), (1, "B"), (2, "C")]),
        200.0,
        60.0,
    );
    let shown = rects(&window);

    assert!(close(fill(&shown[1]), role(ThemeColor::SurfaceRaised)));
    assert_eq!(fill(&shown[2]), Color::CLEAR);
}

#[test]
fn a_click_chooses_the_option_and_what_follows_the_value_shows_it() {
    let selection = State::new(1);
    let mut window = window(&selection);

    window.click(20.0, 14.0);
    assert_eq!(selection.get(), 0);

    window.frame();

    let shown = rects(&window);

    assert!(close(fill(&shown[1]), role(ThemeColor::SurfaceRaised)));
    assert_eq!(fill(&shown[2]), Color::CLEAR);

    // The segment that is chosen can be chosen again.
    window.click(20.0, 14.0);
    assert_eq!(selection.get(), 0);

    window.click(150.0, 14.0);
    assert_eq!(selection.get(), 2);
}

#[test]
fn tab_moves_between_the_segments_and_space_and_enter_choose_the_one_with_focus() {
    let selection = State::new(1);
    let mut window = window(&selection);

    window.press(Key::Tab);
    assert!(window.focus.focused().is_some());

    window.press(Key::Enter);
    assert_eq!(selection.get(), 0);

    window.press(Key::Tab);
    window.press(Key::Tab);
    window.key(KeyKind::Down, Key::Space);
    assert_eq!(selection.get(), 0);
    window.key(KeyKind::Up, Key::Space);
    assert_eq!(selection.get(), 2);

    // Arrows do not move between the segments.
    window.press(Key::Left);
    assert_eq!(selection.get(), 2);
}

#[test]
fn a_pressed_segment_is_the_outline_at_half_and_a_hovered_label_is_primary() {
    let selection = State::new(1);
    let mut window = window(&selection);

    window.move_to(20.0, 14.0);
    window.frame();

    assert!(close(
        glyphs(&window)[0].solid_color().unwrap(),
        role(ThemeColor::Primary)
    ));
    assert_eq!(fill(&rects(&window)[1]), Color::CLEAR);

    window.down(20.0, 14.0);
    window.frame();

    let pressed = fill(&rects(&window)[1]);
    let outline = role(ThemeColor::Outline);

    assert!(
        near(pressed.r, outline.r) && near(pressed.a, 0.5),
        "{pressed:?}"
    );

    window.up(20.0, 14.0);
}

#[test]
fn a_disabled_picker_chooses_nothing_and_shows_every_label_tertiary_with_the_chosen_one_raised() {
    let selection = State::new(1);
    let mut window = Window::sized(
        day_week_month(&selection).into_view().disabled(true),
        200.0,
        60.0,
    );

    window.click(20.0, 14.0);
    assert_eq!(selection.get(), 1);

    assert!(
        glyphs(&window)
            .iter()
            .all(|label| close(label.solid_color().unwrap(), role(ThemeColor::Tertiary)))
    );
    assert!(close(
        fill(&rects(&window)[2]),
        role(ThemeColor::SurfaceRaised)
    ));
}

#[test]
fn labels_that_differ_in_length_get_equal_segments_and_none_wraps() {
    let selection = State::new("End");
    let window = Window::sized(
        Picker::new(
            selection,
            [("End", "End"), ("Center", "Center"), ("Fill", "Fill")],
        ),
        300.0,
        60.0,
    );
    let shown = rects(&window);
    let widths: Vec<f32> = shown[1..].iter().map(|rect| rect.rect.width).collect();

    assert!(
        near(widths[0], widths[1]) && near(widths[1], widths[2]),
        "{widths:?}"
    );
    assert!(near(widths[0] * 3.0 + 4.0 + 4.0, 300.0));

    // One line each: the segments are as high as one line and the padding.
    assert!(shown[1..].iter().all(|rect| near(rect.rect.height, 27.706)));
    assert_eq!(glyphs(&window).len(), 3);
}

#[test]
fn a_picker_takes_the_width_it_is_offered_and_its_own_height() {
    let selection = State::new(0);
    let window = Window::sized(day_week_month(&selection), 90.0, 300.0);

    assert_eq!(
        window.tree.frame(window.root).map(|frame| frame.size()),
        Some(Size::new(90.0, 31.706))
    );
}

struct Last(Rc<RefCell<Vec<String>>>);

impl PickerStyle for Last {
    fn make_body(&self, picker: PickerConfiguration) -> View {
        *self.0.borrow_mut() = picker.labels().to_vec();

        let count = picker.labels().len();
        let shown = picker.clone();

        Button::new(
            Text::new(elg_ui::Prop::from_fn(move || {
                format!("{:?}", shown.selected())
            })),
            move || picker.select(count - 1),
        )
        .into_view()
    }
}

#[test]
fn a_picker_is_the_body_of_its_style_which_is_given_the_labels_and_can_choose() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let selection = State::new(1);
    let mut window = Window::sized(
        day_week_month(&selection)
            .into_view()
            .picker_style(Last(seen.clone())),
        200.0,
        60.0,
    );

    assert_eq!(*seen.borrow(), ["Day", "Week", "Month"]);

    window.click(5.0, 5.0);

    assert_eq!(selection.get(), 2);
}

struct Wild;

impl PickerStyle for Wild {
    fn make_body(&self, picker: PickerConfiguration) -> View {
        // An index past the options chooses nothing.
        picker.select(picker.labels().len());
        picker.select(usize::MAX);

        Text::new("x").into_view()
    }
}

#[test]
fn choosing_an_index_past_the_options_chooses_nothing() {
    let selection = State::new(1);
    let _window = Window::sized(
        day_week_month(&selection).into_view().picker_style(Wild),
        200.0,
        60.0,
    );

    assert_eq!(selection.get(), 1);
}

#[test]
fn the_segmented_style_can_be_set_by_name() {
    let selection = State::new(1);
    let window = Window::sized(
        day_week_month(&selection)
            .into_view()
            .picker_style(SegmentedPickerStyle),
        200.0,
        60.0,
    );

    assert_eq!(rects(&window).len(), 4);
}

#[test]
fn of_options_with_equal_values_only_the_first_segment_is_raised() {
    let selection = State::new(1);
    let window = Window::sized(
        Picker::new(selection, [(1, "A"), (1, "B"), (2, "C")]),
        200.0,
        60.0,
    );
    let shown = rects(&window);

    assert!(close(fill(&shown[1]), role(ThemeColor::SurfaceRaised)));
    assert_eq!(fill(&shown[2]), Color::CLEAR);
    assert_eq!(fill(&shown[3]), Color::CLEAR);
}

#[test]
fn a_picker_with_no_options_is_an_empty_track() {
    let selection = State::new(1);
    let window = Window::sized(
        Picker::new(selection, Vec::<(i32, &str)>::new()),
        200.0,
        60.0,
    );
    let shown = rects(&window);

    assert_eq!(shown.len(), 1);
    assert!(shown[0].rect.width <= 200.0 && shown[0].rect.height.is_finite());
}

#[test]
fn a_menu_picker_shows_the_chosen_option_on_a_button_and_chooses_from_a_menu() {
    let choice = State::new(2);
    let mut window = Window::sized(
        elg_ui::window_layer(
            Picker::new(choice, [(1, "One"), (2, "Two"), (3, "Three")])
                .into_view()
                .picker_style(elg_ui::MenuPickerStyle),
        ),
        300.0,
        200.0,
    );

    window.frame();
    window.relayout();

    let rows = |window: &Window| {
        fn walk(window: &Window, id: elg_ui::ElementId, found: &mut Vec<elg_ui::ElementId>) {
            if window.tree.name(id) == Some("MenuItem") {
                found.push(id);
            }

            for child in window.tree.children(id) {
                walk(window, child, found);
            }
        }

        let mut found = Vec::new();

        walk(window, window.root, &mut found);

        found
    };

    assert!(rows(&window).is_empty());

    window.click(20.0, 15.0);
    window.frame();
    window.relayout();

    let found = rows(&window);

    assert_eq!(found.len(), 3, "a row for each option");

    let third = window.tree.frame(found[2]).unwrap();

    window.click(third.x + 5.0, third.y + 5.0);
    window.frame();
    window.relayout();

    assert_eq!(choice.get(), 3);
    assert!(rows(&window).is_empty(), "the menu closed");
}

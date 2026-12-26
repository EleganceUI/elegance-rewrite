//! Rows of a stack over a ForEach that are selected by a click and by keys.

mod common;

use common::{Window, square};
use elg_platform::{Key, Modifiers, PointerButton};
use elg_reactive::State;
use elg_ui::{
    AccessNode, AccessRole, AccessTree, AccessibilityAction, AccessibilityActionKind, Button,
    EffectsExt, EventExt, ForEach, HStack, IntoView, KeyKind, LazyVStack, PlainRowStyle,
    PointerKind, RowConfiguration, RowSelectedKey, RowStyle, RowStyleExt, ScrollView, SelectionExt,
    VStack, View, ViewExt, build_accessibility_tree, perform_access_request,
};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

fn rows<'a>(items: &'a [i32]) -> impl IntoIterator<Item = i32> + 'a {
    items.iter().copied()
}

fn list(items: &[i32]) -> ForEach {
    let items: Vec<i32> = rows(items).into_iter().collect();

    ForEach::new(
        State::new(items),
        |item| *item,
        |_| square().frame(100.0, 20.0),
    )
}

/// Where row `index` is: 100 by 20, from the top.
fn at(index: usize) -> (f32, f32) {
    (50.0, 20.0 * index as f32 + 10.0)
}

fn flush(window: &mut Window) {
    window.frame();
    window.relayout();
}

fn click(window: &mut Window, index: usize, modifiers: Modifiers, count: u32) {
    let (x, y) = at(index);

    window.move_to(x, y);
    window.events.pointer_button(
        PointerKind::Down,
        point(x, y),
        PointerButton::Left,
        count,
        modifiers,
    );
    window.events.pointer_button(
        PointerKind::Up,
        point(x, y),
        PointerButton::Left,
        count,
        modifiers,
    );
    flush(window);
}

fn point(x: f32, y: f32) -> elg_geometry::Point {
    elg_geometry::Point::new(x, y)
}

/// The modifier of the shortcuts of the system the test runs on: Command on macOS, Control elsewhere.
fn primary() -> Modifiers {
    elg_platform::primary_modifier()
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::default()
    }
}

fn press(window: &mut Window, key: Key, modifiers: Modifiers) {
    window.press_with(key, modifiers);
    flush(window);
}

/// A style that keeps what it was asked to make rows from.
struct Recording(Rc<RefCell<Vec<RowConfiguration>>>);

impl RowStyle for Recording {
    fn make_body(&self, row: RowConfiguration) -> View {
        let content = row.content();

        self.0.borrow_mut().push(row);

        content
    }
}

#[test]
fn a_click_selects_a_row_and_the_style_sees_which() {
    let chosen = State::new(None::<i32>);
    let made = Rc::new(RefCell::new(Vec::new()));
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(list(&[10, 20, 30, 40]))
            .selection(chosen)
            .row_style(Recording(made.clone())),
    );
    let selected = |made: &Rc<RefCell<Vec<RowConfiguration>>>| -> Vec<bool> {
        made.borrow()
            .iter()
            .map(RowConfiguration::is_selected)
            .collect()
    };

    assert_eq!(made.borrow().len(), 4);
    assert_eq!(selected(&made), [false; 4]);

    click(&mut window, 1, Modifiers::default(), 1);

    assert_eq!(chosen.get(), Some(20));
    assert_eq!(selected(&made), [false, true, false, false]);

    // The key of the primary modifier clears the row that is the selection.
    click(&mut window, 1, primary(), 1);
    assert_eq!(chosen.get(), None);

    click(&mut window, 3, Modifiers::default(), 1);
    assert_eq!(chosen.get(), Some(40));

    chosen.set(Some(10));
    flush(&mut window);
    assert_eq!(selected(&made), [true, false, false, false]);

    window.move_to(at(2).0, at(2).1);
    flush(&mut window);
    let hovered: Vec<bool> = made
        .borrow()
        .iter()
        .map(RowConfiguration::is_hovered)
        .collect();
    assert_eq!(hovered, [false, false, true, false]);
}

#[test]
fn controls_in_a_row_keep_their_clicks_and_other_children_are_not_rows() {
    let chosen = State::new(None::<i32>);
    let pressed = Rc::new(Cell::new(0));
    let counted = pressed.clone();
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(square().frame(100.0, 20.0))
            .child(ForEach::new(
                State::new(vec![10, 20]),
                |item| *item,
                move |_| {
                    let counted = counted.clone();

                    HStack::new()
                        .spacing(0.0)
                        .child(Button::new("Go", move || counted.set(counted.get() + 1)))
                        .child(elg_ui::Spacer::new())
                },
            ))
            .selection(chosen)
            .row_style(PlainRowStyle),
    );

    // The first child is not a row.
    window.click(50.0, 10.0);
    flush(&mut window);
    assert_eq!(chosen.get(), None);

    // A click on the button of a row is the button's.
    window.click(6.0, 30.0);
    flush(&mut window);
    assert_eq!(pressed.get(), 1);
    assert_eq!(chosen.get(), None);

    // And one beside it, in the gap, is the row's.
    window.click(90.0, 30.0);
    flush(&mut window);
    assert_eq!(chosen.get(), Some(10));
}

#[test]
fn many_rows_are_selected_by_the_primary_key_a_range_and_select_all() {
    let chosen = State::new(BTreeSet::<i32>::new());
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(list(&[10, 20, 30, 40]))
            .selection(chosen)
            .row_style(PlainRowStyle),
    );
    let set = |items: &[i32]| items.iter().copied().collect::<BTreeSet<i32>>();

    click(&mut window, 1, Modifiers::default(), 1);
    assert_eq!(chosen.get(), set(&[20]));

    click(&mut window, 3, shift(), 1);
    assert_eq!(chosen.get(), set(&[20, 30, 40]));

    // From the same anchor, replacing.
    click(&mut window, 0, shift(), 1);
    assert_eq!(chosen.get(), set(&[10, 20]));

    click(&mut window, 3, primary(), 1);
    assert_eq!(chosen.get(), set(&[10, 20, 40]));

    click(&mut window, 0, primary(), 1);
    assert_eq!(chosen.get(), set(&[20, 40]));

    // Select all is a key of the stack, which has the keys once a click gave it focus.
    press(&mut window, Key::Letter('A'), primary());
    assert_eq!(chosen.get(), set(&[10, 20, 30, 40]));

    click(&mut window, 2, Modifiers::default(), 1);
    assert_eq!(chosen.get(), set(&[30]));
}

#[test]
fn the_keyboard_moves_the_selection_and_enter_activates() {
    let chosen = State::new(None::<i32>);
    let activated = Rc::new(RefCell::new(Vec::new()));
    let heard = activated.clone();
    let made = Rc::new(RefCell::new(Vec::new()));
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(list(&[10, 20, 30, 40]))
            .selection_with(chosen, move |options| {
                options.on_activate(move |key: &i32| heard.borrow_mut().push(*key))
            })
            .row_style(Recording(made.clone())),
    );
    let focused = |made: &Rc<RefCell<Vec<RowConfiguration>>>| -> Vec<bool> {
        made.borrow()
            .iter()
            .map(RowConfiguration::is_focused)
            .collect()
    };

    // One stop of Tab; the first Down selects the first row.
    press(&mut window, Key::Tab, Modifiers::default());
    press(&mut window, Key::Down, Modifiers::default());
    assert_eq!(chosen.get(), Some(10));
    assert_eq!(focused(&made), [true, false, false, false]);

    press(&mut window, Key::Down, Modifiers::default());
    press(&mut window, Key::Down, Modifiers::default());
    assert_eq!(chosen.get(), Some(30));
    assert_eq!(focused(&made), [false, false, true, false]);

    press(&mut window, Key::Up, Modifiers::default());
    assert_eq!(chosen.get(), Some(20));

    press(&mut window, Key::End, Modifiers::default());
    assert_eq!(chosen.get(), Some(40));

    // No wrap.
    press(&mut window, Key::Down, Modifiers::default());
    assert_eq!(chosen.get(), Some(40));

    press(&mut window, Key::Home, Modifiers::default());
    assert_eq!(chosen.get(), Some(10));

    press(&mut window, Key::Enter, Modifiers::default());
    assert_eq!(*activated.borrow(), [10]);

    // A double click selects, then activates.
    click(&mut window, 2, Modifiers::default(), 1);
    click(&mut window, 2, Modifiers::default(), 2);
    assert_eq!(chosen.get(), Some(30));
    assert_eq!(*activated.borrow(), [10, 30]);
}

#[test]
fn shift_with_the_arrows_extends_and_a_horizontal_stack_uses_left_and_right() {
    let chosen = State::new(BTreeSet::<i32>::new());
    let mut window = Window::fill(
        HStack::new()
            .spacing(0.0)
            .child(ForEach::new(
                State::new(vec![10, 20, 30, 40]),
                |item| *item,
                |_| square().frame(20.0, 20.0),
            ))
            .selection(chosen)
            .row_style(PlainRowStyle),
    );
    let set = |items: &[i32]| items.iter().copied().collect::<BTreeSet<i32>>();

    window.click(30.0, 10.0);
    flush(&mut window);
    assert_eq!(chosen.get(), set(&[20]));

    press(&mut window, Key::Right, shift());
    press(&mut window, Key::Right, shift());
    assert_eq!(chosen.get(), set(&[20, 30, 40]));

    press(&mut window, Key::Left, shift());
    assert_eq!(chosen.get(), set(&[20, 30]));

    press(&mut window, Key::Left, Modifiers::default());
    assert_eq!(chosen.get(), set(&[20]));

    // The other axis is not this stack's.
    press(&mut window, Key::Down, Modifiers::default());
    assert_eq!(chosen.get(), set(&[20]));
}

#[test]
fn keys_of_a_control_in_a_row_are_its_own() {
    let chosen = State::new(None::<i32>);
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(ForEach::new(
                State::new(vec![10, 20]),
                |item| *item,
                |_| Button::new("Go", || {}),
            ))
            .selection(chosen)
            .row_style(PlainRowStyle),
    );

    // Tab goes to the stack, then to the button of the first row.
    press(&mut window, Key::Tab, Modifiers::default());
    press(&mut window, Key::Tab, Modifiers::default());
    press(&mut window, Key::Down, Modifiers::default());

    assert_eq!(chosen.get(), None);
}

#[test]
fn a_disabled_stack_takes_no_clicks_and_no_keys() {
    let chosen = State::new(None::<i32>);
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(list(&[10, 20]))
            .selection(chosen)
            .row_style(PlainRowStyle)
            .disabled(true),
    );

    click(&mut window, 1, Modifiers::default(), 1);
    press(&mut window, Key::Tab, Modifiers::default());
    press(&mut window, Key::Down, Modifiers::default());

    assert_eq!(chosen.get(), None);
}

fn tree_of(window: &Window) -> AccessTree {
    build_accessibility_tree(
        &window.tree,
        window.root,
        "Test",
        elg_geometry::Size::new(100.0, 100.0),
        window.focus.focused(),
    )
}

fn nodes_with(tree: &AccessTree, role: AccessRole) -> Vec<&AccessNode> {
    tree.nodes
        .iter()
        .filter(|node| node.info.role == role)
        .collect()
}

#[test]
fn screen_readers_see_a_list_box_of_options_and_can_select_one() {
    let chosen = State::new(BTreeSet::from([20]));
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(list(&[10, 20, 30, 40]))
            .selection(chosen)
            .row_style(PlainRowStyle),
    );
    let tree = tree_of(&window);
    let boxes = nodes_with(&tree, AccessRole::ListBox);
    let options = nodes_with(&tree, AccessRole::ListBoxOption);

    assert_eq!(boxes.len(), 1);
    assert!(boxes[0].info.multiselectable);
    assert!(boxes[0].info.can_focus);
    assert_eq!(options.len(), 4);
    assert!(!options[0].info.selected);
    assert!(options[1].info.selected);

    let done = perform_access_request(
        &window.tree,
        window.root,
        &window.focus,
        &tree,
        options[2].id,
        &AccessibilityAction::new(AccessibilityActionKind::Click),
    );

    flush(&mut window);

    assert!(done);
    assert_eq!(chosen.get(), BTreeSet::from([30]));
}

#[test]
fn what_is_in_a_row_can_read_whether_it_is_selected() {
    let chosen = State::new(None::<i32>);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let reading = seen.clone();
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(ForEach::new(
                State::new(vec![10, 20]),
                |item| *item,
                move |item| {
                    let (item, reading) = (*item, reading.clone());

                    square()
                        .frame(100.0, 20.0)
                        .opacity(elg_ui::Prop::from_environment(move |environment| {
                            reading
                                .borrow_mut()
                                .push((item, environment.get::<RowSelectedKey>()));

                            1.0_f32
                        }))
                },
            ))
            .selection(chosen)
            .row_style(PlainRowStyle),
    );

    assert!(seen.borrow().iter().all(|(_, selected)| !selected));

    chosen.set(Some(20));
    flush(&mut window);

    assert!(seen.borrow().contains(&(20, true)));
    assert!(!seen.borrow().contains(&(10, true)));
}

#[test]
fn a_selectable_text_in_a_row_does_not_select_and_the_press_selects_the_row() {
    let chosen = State::new(None::<i32>);
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(ForEach::new(
                State::new(vec![10, 20]),
                |item| *item,
                |_| elg_ui::Text::new("Row").selectable(true),
            ))
            .selection(chosen)
            .row_style(PlainRowStyle),
    );

    window.events.pointer_button(
        PointerKind::Down,
        point(5.0, 5.0),
        PointerButton::Left,
        2,
        Modifiers::default(),
    );
    window.events.pointer_button(
        PointerKind::Up,
        point(5.0, 5.0),
        PointerButton::Left,
        2,
        Modifiers::default(),
    );
    flush(&mut window);

    assert_eq!(chosen.get(), Some(10));
}

#[test]
fn keys_that_the_list_does_not_take_are_not_consumed() {
    let chosen = State::new(None::<i32>);
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(list(&[10, 20]))
            .selection(chosen)
            .row_style(PlainRowStyle),
    );

    press(&mut window, Key::Tab, Modifiers::default());
    window.key(KeyKind::Down, Key::Letter('Q'));

    assert!(!window.events.consumed());
}

#[allow(dead_code)]
fn unused(_: &dyn IntoView) {}

#[test]
fn the_default_style_fills_the_selected_row_with_the_tint_and_builds_when_disabled() {
    let chosen = State::new(Some(20));
    let window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(list(&[10, 20, 30]))
            .selection(chosen),
    );
    let tint = elg_ui::EnvironmentValues::new().get::<elg_ui::TintKey>();
    let filled = window
        .tree
        .paint(window.root, 1.0)
        .commands
        .iter()
        .filter(|command| {
            matches!(command, elg_render::display::Command::Rect(rect)
                if rect.fill == elg_paint::ShapeStyle::Color(tint))
        })
        .count();

    assert_eq!(filled, 1);

    // With the style given, and disabled, it builds all the same.
    let _ = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(list(&[10, 20, 30]))
            .selection(chosen)
            .row_style(elg_ui::HighlightRowStyle::new().corner_radius(0.0))
            .disabled(true),
    );
}

#[test]
fn the_rows_of_a_lazy_stack_are_selected_by_key_built_or_not() {
    elg_animation::set_frame_time(100.0);

    let chosen = State::new(None::<i32>);
    let items: Vec<i32> = (0..1000).collect();
    let mut window = Window::fill(ScrollView::new(
        LazyVStack::new(ForEach::new(
            State::new(items),
            |item| *item,
            |_| square().frame(100.0, 20.0),
        ))
        .spacing(0.0)
        .selection(chosen)
        .row_style(PlainRowStyle),
    ));

    flush(&mut window);
    window.click(50.0, 50.0);
    flush(&mut window);
    assert_eq!(chosen.get(), Some(2));

    // End is a row that is far out of what is made, and the stack scrolls to it.
    press(&mut window, Key::End, Modifiers::default());

    for step in 0..40 {
        elg_animation::set_frame_time(100.0 + f64::from(step) * 0.05);
        flush(&mut window);
    }

    assert_eq!(chosen.get(), Some(999));

    // The last row is at the bottom of the view.
    window.click(50.0, 90.0);
    flush(&mut window);
    assert_eq!(chosen.get(), Some(999));

    press(&mut window, Key::Up, Modifiers::default());
    assert_eq!(chosen.get(), Some(998));

    elg_animation::set_frame_time(0.0);
}

#[test]
fn a_row_that_is_far_out_in_a_lazy_stack_of_rows_that_differ_in_height_is_brought_into_sight() {
    elg_animation::set_frame_time(100.0);

    let chosen = State::new(None::<i32>);
    let items: Vec<i32> = (0..1000).collect();
    let mut window = Window::fill(ScrollView::new(
        LazyVStack::new(ForEach::new(
            State::new(items),
            |item| *item,
            // What is made is not what the stack first thinks the rows are.
            |item| square().frame(100.0, if *item < 500 { 20.0 } else { 60.0 }),
        ))
        .spacing(0.0)
        .selection(chosen)
        .row_style(PlainRowStyle),
    ));

    flush(&mut window);
    window.click(50.0, 10.0);
    flush(&mut window);
    press(&mut window, Key::End, Modifiers::default());

    for step in 0..80 {
        elg_animation::set_frame_time(100.0 + f64::from(step) * 0.05);
        flush(&mut window);
    }

    assert_eq!(chosen.get(), Some(999));

    // The last row, 60 points high, is at the bottom of the view.
    window.click(50.0, 90.0);
    flush(&mut window);
    assert_eq!(chosen.get(), Some(999));

    press(&mut window, Key::Up, Modifiers::default());
    assert_eq!(chosen.get(), Some(998));

    elg_animation::set_frame_time(0.0);
}

fn golden_rows(chosen: Option<i32>) -> Window {
    let selected = State::new(chosen);

    Window::sized(
        LazyVStack::new(ForEach::new(
            State::new(vec![1, 2, 3]),
            |item| *item,
            |item| {
                elg_ui::Text::new(format!("Row {item}")).frame_flexible(
                    elg_ui::FlexibleFrameOptions {
                        max_width: Some(f32::INFINITY),
                        ..Default::default()
                    },
                )
            },
        ))
        .spacing(0.0)
        .selection(selected)
        .frame(180.0, 100.0),
        200.0,
        120.0,
    )
}

/// The rectangles that rows draw, in order: the background and then the ring of each row.
fn row_rects(window: &Window) -> Vec<elg_render::display::RectCommand> {
    window
        .tree
        .paint(window.root, 1.0)
        .commands
        .into_iter()
        .filter_map(|command| match command {
            elg_render::display::Command::Rect(rect) => Some(rect),
            _ => None,
        })
        .collect()
}

#[test]
fn the_default_style_lays_rows_out_as_the_reference_does_and_fills_the_selected_one() {
    let window = golden_rows(Some(2));
    let rects = row_rects(&window);
    let backgrounds: Vec<_> = rects
        .iter()
        .filter(|rect| rect.border_width == 0.0)
        .collect();
    let tint = elg_ui::EnvironmentValues::new().get::<elg_ui::TintKey>();

    // Three rows of the height of 15 point text with 4 points above and below, in the middle of 100.
    assert_eq!(backgrounds.len(), 3);

    for (rect, y) in backgrounds.iter().zip([7.355, 35.785, 64.215]) {
        assert!((rect.rect.y - y).abs() < 0.01, "{:?}", rect.rect);
        assert!((rect.rect.height - 28.43).abs() < 0.01, "{:?}", rect.rect);
        assert_eq!(rect.rect.width, 180.0);
    }

    // Only the second is filled, with the tint.
    assert_eq!(backgrounds[1].fill, elg_paint::ShapeStyle::Color(tint));
    assert_eq!(
        backgrounds[0].fill,
        elg_paint::ShapeStyle::Color(elg_paint::Color::CLEAR)
    );

    // Its text is in the colour that is on the tint; the others are in the foreground.
    let glyph_colors: Vec<elg_paint::Color> = window
        .tree
        .paint(window.root, 1.0)
        .commands
        .into_iter()
        .filter_map(|command| match command {
            elg_render::display::Command::Glyphs(run) => run.solid_color(),
            _ => None,
        })
        .collect();

    assert_eq!(glyph_colors.len(), 3);
    assert_eq!(glyph_colors[1], elg_paint::Color::WHITE);
    assert_ne!(glyph_colors[0], elg_paint::Color::WHITE);
}

#[test]
fn a_hovered_row_is_filled_with_the_outline_at_half_strength_and_a_selected_one_has_no_ring() {
    let mut window = golden_rows(None);
    let outline = elg_ui::EnvironmentValues::new()
        .color(elg_ui::ThemeColor::Outline)
        .with_opacity(0.5);

    window.move_to(90.0, 50.0);
    flush(&mut window);

    let fills: Vec<_> = row_rects(&window)
        .into_iter()
        .filter(|rect| rect.border_width == 0.0)
        .map(|rect| rect.fill)
        .collect();

    assert_eq!(fills[1], elg_paint::ShapeStyle::Color(outline));
    assert_eq!(
        fills[0],
        elg_paint::ShapeStyle::Color(elg_paint::Color::CLEAR)
    );

    // Tab gives the stack the keys and Down moves to the first row, which is selected and so shows
    // no ring: the rings are as clear as when nothing has focus.
    let mut window = golden_rows(None);

    press(&mut window, Key::Tab, Modifiers::default());
    press(&mut window, Key::Down, Modifiers::default());

    let rings: Vec<_> = row_rects(&window)
        .into_iter()
        .filter(|rect| rect.border_width == 2.0)
        .map(|rect| rect.border)
        .collect();

    assert_eq!(rings.len(), 3);
    assert!(rings.iter().all(|ring| *ring == elg_paint::Color::CLEAR));
}

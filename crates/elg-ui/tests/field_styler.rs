//! The styler of a text field: spans of its text that have a font, a colour, a background or lines
//! of their own, asked for when the text changes.

mod common;

use common::Window;
use elg_core::{AppCode, ErrorAction, begin_app_errors, end_app_errors, handle_app_errors};
use elg_geometry::CornerRadii;
use elg_paint::Color;
use elg_platform::Key;
use elg_reactive::State;
use elg_render::display::{Clip, Command, GlyphRun, RectCommand};
use elg_ui::{
    IntoView, KeyEvent, KeyKind, RunStyle, TextField, TextInputEvent, TextSpan, ViewExt, Weight,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const RED: Color = Color::new(1.0, 0.0, 0.0, 1.0);
const YELLOW: Color = Color::new(1.0, 1.0, 0.0, 1.0);

fn field_with(text: &State<String>, styler: impl Fn(&str) -> Vec<TextSpan> + 'static) -> Window {
    Window::sized(
        TextField::new("Name", *text)
            .styler(styler)
            .into_view()
            .frame(180.0, 32.0),
        200.0,
        60.0,
    )
}

fn commands(window: &mut Window) -> Vec<Command> {
    window.frame();
    window.relayout();

    window.tree.paint(window.root, 1.0).commands
}

fn clip(commands: &[Command]) -> Clip {
    commands
        .iter()
        .find_map(|command| match command {
            Command::Clip(clip) => Some(clip.clone()),
            _ => None,
        })
        .expect("the text is in a clip")
}

fn glyph_runs(clip: &Clip) -> Vec<GlyphRun> {
    clip.children
        .iter()
        .filter_map(|command| match command {
            Command::Glyphs(run) => Some(run.clone()),
            _ => None,
        })
        .collect()
}

fn backgrounds(clip: &Clip) -> Vec<RectCommand> {
    clip.children
        .iter()
        .filter_map(|command| match command {
            Command::Rect(rect) if rect.radii == CornerRadii::all(3.0) => Some(rect.clone()),
            _ => None,
        })
        .collect()
}

fn type_(window: &mut Window, text: &str) {
    window
        .events
        .text_input(&TextInputEvent::Commit(text.to_owned()));
    window.frame();
}

/// Marks the word "world" in red on yellow.
fn mark_world(text: &str) -> Vec<TextSpan> {
    text.find("world")
        .map(|at| TextSpan::new(at, at + 5).style(RunStyle::new().color(RED).background(YELLOW)))
        .into_iter()
        .collect()
}

#[test]
fn the_spans_of_a_styler_colour_their_text_and_put_a_background_behind_it() {
    let content = State::new("hello world".to_owned());
    let mut window = field_with(&content, mark_world);
    let inside = clip(&commands(&mut window));
    let runs = glyph_runs(&inside);

    // "hello " in the colour of the text and "world" in red.
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0].glyphs.len(), 5);
    assert_eq!(runs[1].glyphs.len(), 5);
    assert_eq!(runs[1].solid_color(), Some(RED));
    assert_ne!(runs[0].solid_color(), Some(RED));

    let marked = backgrounds(&inside);

    assert_eq!(marked.len(), 1);
    assert!(marked[0].rect.x > 20.0, "{:?}", marked[0].rect);
}

#[test]
fn the_styler_is_asked_when_the_text_changes_and_not_for_each_frame() {
    let asked = Rc::new(Cell::new(0));
    let counted = asked.clone();
    let content = State::new("hello".to_owned());
    let mut window = field_with(&content, move |_| {
        counted.set(counted.get() + 1);

        Vec::new()
    });

    // The field has the focus, so that typing is its.
    window.click(100.0, 16.0);

    for _ in 0..4 {
        commands(&mut window);
    }

    let before = asked.get();

    assert!(before >= 1);

    type_(&mut window, "!");
    commands(&mut window);
    commands(&mut window);

    assert_eq!(asked.get(), before + 1);
}

#[test]
fn spans_that_are_outside_empty_overlapping_unsorted_or_inside_a_character_are_left_out() {
    // The accent takes bytes 1 and 2.
    let content = State::new("h\u{e9}llo wor".to_owned());
    let mut window = field_with(&content, |_| {
        let bold = RunStyle::new().weight(Weight::Bold);
        let (backwards_from, backwards_to) = (4, 3);

        vec![
            TextSpan::new(6, 9).style(RunStyle::new().color(RED)),
            TextSpan::new(0, 2).style(bold.clone()),
            // Overlaps the one before in the sorted order.
            TextSpan::new(1, 4).style(bold),
            TextSpan::new(backwards_from, backwards_to),
            TextSpan::new(40, 50),
        ]
    });
    let runs = glyph_runs(&clip(&commands(&mut window)));

    // "h" in bold, "\u{e9}llo " in the regular face, "wor" in red.
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert_eq!(runs[2].solid_color(), Some(RED));
}

#[test]
fn a_styler_that_throws_leaves_the_text_unstyled_and_is_reported() {
    begin_app_errors();

    let content = State::new("hello world".to_owned());
    let mut window = field_with(&content, |_| panic!("the app's styler"));
    let runs = glyph_runs(&clip(&commands(&mut window)));

    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].glyphs.len(), 10);

    let reports: Rc<RefCell<Vec<(String, AppCode)>>> = Rc::default();
    let sink = reports.clone();

    handle_app_errors(&mut |exception, code| {
        sink.borrow_mut().push((exception.message(), code));

        ErrorAction::Resume
    });
    end_app_errors();

    // Once for the text, however many times it was shaped.
    assert_eq!(
        *reports.borrow(),
        [("the app's styler".to_owned(), AppCode::Callback)]
    );
}

#[test]
fn a_secure_field_is_never_styled() {
    let asked = Rc::new(Cell::new(0));
    let counted = asked.clone();
    let content = State::new("hunter2".to_owned());
    let mut window = Window::sized(
        TextField::new("Password", content)
            .secure(true)
            .styler(move |_| {
                counted.set(counted.get() + 1);

                vec![TextSpan::new(0, 3).style(RunStyle::new().color(RED))]
            })
            .into_view()
            .frame(180.0, 32.0),
        200.0,
        60.0,
    );
    let runs = glyph_runs(&clip(&commands(&mut window)));

    assert_eq!(asked.get(), 0);
    assert_eq!(runs.len(), 1);
}

#[test]
fn what_an_input_method_composes_moves_the_spans_after_it_and_grows_the_one_it_is_in() {
    let content = State::new("abcd".to_owned());
    let mut window = field_with(&content, |_| {
        vec![TextSpan::new(2, 4).style(RunStyle::new().color(RED))]
    });

    // The caret between "ab" and "cd".
    window.click(100.0, 16.0);

    for key in [Key::Home, Key::Right, Key::Right] {
        window.events.key(KeyEvent::new(KeyKind::Down, key));
        window.frame();
    }

    window.events.text_input(&TextInputEvent::Composition {
        text: "XY".to_owned(),
        cursor: 2,
    });
    window.frame();

    let runs = glyph_runs(&clip(&commands(&mut window)));

    // "abXY" in the colour of the text, and the span, which began at the caret, after it.
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0].glyphs.len(), 4);
    assert_eq!(
        (runs[1].glyphs.len(), runs[1].solid_color()),
        (2, Some(RED))
    );
}

/// A mention in the text of a field, which the styler shows as a label.
const MENTION: &str = "see <@7> now";

fn mention(text: &str) -> Vec<TextSpan> {
    text.find("<@7>")
        .map(|at| {
            vec![
                TextSpan::new(at, at + 4)
                    .label("Ada")
                    .style(RunStyle::new().color(RED)),
            ]
        })
        .unwrap_or_default()
}

/// A field with a mention, focused, with the caret at the start.
fn field_with_a_mention(text: &State<String>) -> Window {
    let mut window = field_with(text, mention);

    window.click(100.0, 16.0);
    key(&mut window, Key::Home);

    window
}

fn key(window: &mut Window, key: Key) {
    window.events.key(KeyEvent::new(KeyKind::Down, key));
    window.frame();
}

fn keys(window: &mut Window, key_: Key, times: usize) {
    for _ in 0..times {
        key(window, key_);
    }
}

#[test]
fn a_span_with_a_label_shows_the_label_in_the_place_of_its_text() {
    let content = State::new(MENTION.to_owned());
    let mut window = field_with(&content, mention);
    let runs = glyph_runs(&clip(&commands(&mut window)));
    let counts: Vec<usize> = runs.iter().map(|run| run.glyphs.len()).collect();

    // "see now" without its spaces, and "Ada" in the colour of the span: not the four letters of
    // the markup.
    assert_eq!(counts, [6, 3], "{runs:?}");
    assert_eq!(runs[1].solid_color(), Some(RED));
    assert_eq!(content.get(), MENTION);
}

#[test]
fn the_caret_goes_around_a_label_and_text_typed_there_is_before_or_after_it() {
    let content = State::new(MENTION.to_owned());
    let mut window = field_with_a_mention(&content);

    keys(&mut window, Key::Right, 5);
    type_(&mut window, "X");

    assert_eq!(content.get(), "see <@7>X now");

    keys(&mut window, Key::Left, 2);
    type_(&mut window, "Y");

    assert_eq!(content.get(), "see Y<@7>X now");
}

#[test]
fn backspace_and_delete_take_a_whole_label() {
    let content = State::new(MENTION.to_owned());
    let mut window = field_with_a_mention(&content);

    keys(&mut window, Key::Right, 5);
    key(&mut window, Key::Backspace);

    assert_eq!(content.get(), "see  now");

    let content = State::new(MENTION.to_owned());
    let mut window = field_with_a_mention(&content);

    keys(&mut window, Key::Right, 4);
    key(&mut window, Key::Delete);

    assert_eq!(content.get(), "see  now");
}

#[test]
fn a_press_on_a_label_puts_the_caret_before_or_after_it_and_never_inside() {
    let content = State::new(MENTION.to_owned());
    let mut window = field_with(&content, mention);

    // Wherever the label is on the screen, the text is typed at one of its ends.
    for x in (20..60).step_by(4) {
        content.set(MENTION.to_owned());
        window.click(x as f32, 16.0);
        type_(&mut window, "Q");

        let typed = content.get();

        assert!(typed.contains("<@7>"), "{typed:?} from a press at {x}");
    }
}

#[test]
fn a_label_that_is_gone_with_the_text_it_labelled_leaves_the_rest_as_it_was() {
    let content = State::new(MENTION.to_owned());
    let mut window = field_with(&content, mention);

    commands(&mut window);
    content.set("see now".to_owned());

    let runs = glyph_runs(&clip(&commands(&mut window)));

    assert_eq!(runs.iter().map(|run| run.glyphs.len()).sum::<usize>(), 6);
}

#[test]
fn the_caret_after_a_label_is_drawn_right_after_it() {
    let content = State::new(MENTION.to_owned());
    let mut window = field_with_a_mention(&content);

    keys(&mut window, Key::Right, 5);

    let drawn = clip(&commands(&mut window));
    let label = glyph_runs(&drawn)
        .into_iter()
        .find(|run| run.solid_color() == Some(RED))
        .expect("the label is drawn")
        .bounds;
    let caret = drawn
        .children
        .iter()
        .find_map(|command| match command {
            Command::Rect(rect) if (rect.rect.width - 1.5).abs() < 0.01 => Some(rect.rect),
            _ => None,
        })
        .expect("the caret is drawn");

    // Just after the label, and not after the space that follows it.
    assert!(
        caret.x >= label.max_x() - 1.0 && caret.x <= label.max_x() + 3.0,
        "caret at {}, label ends at {}",
        caret.x,
        label.max_x()
    );
}

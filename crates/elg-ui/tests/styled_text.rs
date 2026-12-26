//! Styled text: runs with a font, a colour, a background or lines of their own, laid out as one
//! text. The numbers are those of the C++ golden list `styled text: background, underline and
//! strikethrough runs`, drawn with the same checked-in test font, except where the test says.

mod common;

use common::{Window, environment_with_fonts, test_fonts};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_reactive::{State, flush_effects};
use elg_render::display::{Command, GlyphRun, RectCommand};
use elg_ui::{
    AccessNode, AccessRole, AccessTree, EnvironmentValues, EventExt, Font, FontExt, IntoView,
    Mount, RunStyle, ShapeExt, StyledText, TextRun, ThemeColor, TreeRef, View, ViewExt, Weight,
    build_accessibility_tree,
};
use std::cell::RefCell;
use std::rc::Rc;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.02
}

struct Shown {
    tree: TreeRef,
    mount: Mount,
}

impl Shown {
    fn new(view: &View, environment: EnvironmentValues) -> Self {
        let tree = TreeRef::new();
        let mount = Mount::new(&tree, view, environment);

        Self { tree, mount }
    }

    fn size(&self, width: Option<f32>) -> Size {
        self.tree.size_that_fits(
            self.mount.root(),
            ProposedSize {
                width,
                height: None,
            },
        )
    }

    fn commands(&self, width: Option<f32>) -> Vec<Command> {
        let proposal = ProposedSize {
            width,
            height: None,
        };

        self.tree.size_that_fits(self.mount.root(), proposal);
        self.tree
            .place(self.mount.root(), Point::default(), proposal);

        self.tree.paint(self.mount.root(), 1.0).commands
    }
}

fn rects(commands: &[Command]) -> Vec<&RectCommand> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Rect(rect) => Some(rect),
            _ => None,
        })
        .collect()
}

fn glyph_runs(commands: &[Command]) -> Vec<&GlyphRun> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Glyphs(run) => Some(run),
            _ => None,
        })
        .collect()
}

const YELLOW: Color = Color::new(1.0, 214.0 / 255.0, 10.0 / 255.0, 1.0);

fn marked() -> RunStyle {
    RunStyle::new().background(YELLOW)
}

/// The runs of the golden scene.
fn golden() -> View {
    StyledText::new([
        TextRun::new("Plain "),
        TextRun::new("marked").style(marked()),
        TextRun::new(" underlined").style(RunStyle::new().underline(true)),
        TextRun::new(" struck").style(RunStyle::new().strikethrough(true)),
        TextRun::new(" bold").style(RunStyle::new().weight(Weight::Bold)),
    ])
    .into_view()
    .frame(190.0, 50.0)
}

fn has_rect(rects: &[&RectCommand], at: (f32, f32, f32, f32)) -> bool {
    rects.iter().any(|rect| {
        near(rect.rect.x, at.0)
            && near(rect.rect.y, at.1)
            && near(rect.rect.width, at.2)
            && near(rect.rect.height, at.3)
    })
}

#[test]
fn the_background_and_the_lines_are_where_the_c_plus_plus_golden_list_has_them() {
    let environment = environment_with_fonts();
    let primary = environment.color(ThemeColor::Primary);
    let shown = Shown::new(&golden(), environment);
    let commands = shown.commands(Some(190.0));
    let rects = rects(&commands);

    // The background of "marked", with its corners of radius 3.
    let background = rects
        .iter()
        .find(|rect| rect.fill == ShapeStyle::Color(YELLOW))
        .expect("a background");

    assert!(has_rect(&rects, (44.528, 5.570, 58.330, 18.430)));
    assert_eq!(background.radii, elg_geometry::CornerRadii::all(3.0));

    // The underline of " underlined", and the line through " struck" on the second line, in the
    // colour of the text.
    assert!(has_rect(&rects, (100.858, 23.0, 81.015, 1.0)));
    assert!(has_rect(&rects, (8.128, 36.0, 43.275, 1.0)));

    for line in rects.iter().filter(|rect| rect.rect.height == 1.0) {
        assert_eq!(line.fill, ShapeStyle::Color(primary));
    }

    // The C++ list has a fourth rectangle, 3.9 points wide at (181.873, 16): the line through the
    // space of " struck" that hangs at the end of the first line. Here it is not drawn.
    assert_eq!(rects.len(), 3, "{rects:?}");
}

#[test]
fn the_decorations_are_drawn_before_the_glyphs_and_the_backgrounds_before_the_lines() {
    let shown = Shown::new(&golden(), environment_with_fonts());
    let commands = shown.commands(Some(190.0));
    let first_glyphs = commands
        .iter()
        .position(|command| matches!(command, Command::Glyphs(_)))
        .expect("glyphs");
    let background = commands
        .iter()
        .position(|command| matches!(command, Command::Rect(rect) if rect.rect.height > 2.0))
        .expect("a background");
    let line = commands
        .iter()
        .position(|command| matches!(command, Command::Rect(rect) if rect.rect.height == 1.0))
        .expect("a line");

    assert!(background < line && line < first_glyphs);
}

#[test]
fn a_run_in_a_weight_or_a_colour_is_drawn_in_that_face_and_that_colour() {
    let environment = environment_with_fonts();
    let primary = environment.color(ThemeColor::Primary);
    let red = Color::new(1.0, 0.0, 0.0, 1.0);
    let view = StyledText::new([
        TextRun::new("plain "),
        TextRun::new("bold ").style(RunStyle::new().weight(Weight::Bold)),
        TextRun::new("red").style(RunStyle::new().color(red)),
    ])
    .into_view();
    let commands = Shown::new(&view, environment).commands(None);
    let runs = glyph_runs(&commands);

    // Regular in the colour of the text, bold in the colour of the text, regular in red.
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert_ne!(runs[0].font, runs[1].font);
    assert_eq!(runs[0].solid_color(), Some(primary));
    assert_eq!(runs[1].solid_color(), Some(primary));
    assert_eq!(runs[2].solid_color(), Some(red));
    assert_eq!(runs[2].font, runs[0].font);
}

#[test]
fn lines_wrap_across_runs_and_a_run_with_a_background_stays_whole_on_a_line() {
    let environment = environment_with_fonts();
    let make = |background: bool| {
        let style = if background {
            marked()
        } else {
            RunStyle::new()
        };

        StyledText::new([TextRun::new("aaa "), TextRun::new("bbb ccc").style(style)]).into_view()
    };
    let shown = |background: bool| Shown::new(&make(background), environment.clone());
    let one_line = shown(false).size(None);
    // Room for "aaa bbb", not for the whole.
    let width = shown(false).size(None).width - 18.0;

    assert!(shown(false).size(Some(width)).height > one_line.height * 1.9);

    // The run with a background is not split: one background, on the second line.
    let commands = shown(true).commands(Some(width));
    let backgrounds = rects(&commands);

    assert_eq!(backgrounds.len(), 1);
    assert!(backgrounds[0].rect.y > one_line.height);
}

#[test]
fn a_new_line_in_a_run_starts_a_paragraph() {
    let environment = environment_with_fonts();
    let one = Shown::new(&StyledText::new(["a b"]).into_view(), environment.clone()).size(None);
    let two = Shown::new(&StyledText::new(["a\nb"]).into_view(), environment).size(None);

    assert!(near(two.height, 2.0 * one.height), "{one:?} {two:?}");
}

#[test]
fn the_font_and_the_colour_come_from_the_environment_of_the_view() {
    let environment = environment_with_fonts();
    let green = Color::new(0.0, 1.0, 0.0, 1.0);
    let plain = StyledText::new(["Save"]).into_view();
    let bigger = StyledText::new(["Save"])
        .into_view()
        .font(Font::platform(30.0, Weight::Regular));
    let coloured = StyledText::new(["Save"])
        .into_view()
        .foreground_style(green);

    let size = |view: &View| Shown::new(view, environment.clone()).size(None);

    assert!(near(size(&plain).height, 20.43));
    assert!(near(size(&bigger).height, 40.86));

    let commands = Shown::new(&coloured, environment).commands(None);

    assert_eq!(glyph_runs(&commands)[0].solid_color(), Some(green));
}

#[test]
fn a_change_of_the_font_makes_the_text_lay_out_again() {
    let font = State::new(Font::platform(15.0, Weight::Regular));
    let view = StyledText::new(["Save"]).into_view().font(font);
    let shown = Shown::new(&view, environment_with_fonts());

    assert!(near(shown.size(None).height, 20.43));

    font.set(Font::platform(30.0, Weight::Regular));
    flush_effects();

    assert!(near(shown.size(None).height, 40.86));
}

fn tree_of(window: &Window) -> AccessTree {
    build_accessibility_tree(
        &window.tree,
        window.root,
        "Test",
        Size::new(100.0, 100.0),
        window.focus.focused(),
    )
}

fn labels(tree: &AccessTree) -> Vec<&AccessNode> {
    tree.nodes
        .iter()
        .filter(|node| node.info.role == AccessRole::Label)
        .collect()
}

#[test]
fn a_screen_reader_reads_the_text_of_all_the_runs_and_nothing_where_there_is_none() {
    let window = Window::fill(StyledText::new([
        TextRun::new("Hello, "),
        TextRun::new("world").style(RunStyle::new().weight(Weight::Bold)),
    ]));
    let tree = tree_of(&window);
    let labels = labels(&tree);

    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].info.label, "Hello, world");

    let empty = Window::fill(StyledText::new([TextRun::new("")]));

    assert!(labels_of(&empty).is_empty());
}

fn labels_of(window: &Window) -> Vec<String> {
    let tree = tree_of(window);

    labels(&tree)
        .iter()
        .map(|node| node.info.label.clone())
        .collect()
}

/// Two runs that do something and a plain one, in a window wide enough for them on one line. The
/// first run is about 65 points across, the second begins after it.
fn tappable(log: &Rc<RefCell<Vec<&'static str>>>) -> Window {
    let first = log.clone();
    let second = log.clone();

    Window::sized(
        StyledText::new([
            TextRun::new("aaaaaaaa").on_tap(move || first.borrow_mut().push("first")),
            TextRun::new("bbbbbbbb").on_tap(move || second.borrow_mut().push("second")),
            TextRun::new("cc"),
        ]),
        400.0,
        100.0,
    )
}

#[test]
fn a_press_and_a_release_on_the_same_run_is_a_tap_of_that_run() {
    let log = Rc::default();
    let mut window = tappable(&log);

    window.click(20.0, 10.0);
    window.click(100.0, 10.0);

    assert_eq!(*log.borrow(), ["first", "second"]);
}

#[test]
fn a_press_on_one_run_and_a_release_on_another_or_on_none_is_no_tap() {
    let log = Rc::default();
    let mut window = tappable(&log);

    window.move_to(20.0, 10.0);
    window.down(20.0, 10.0);
    window.up(100.0, 10.0);

    window.move_to(100.0, 10.0);
    window.down(100.0, 10.0);
    window.up(300.0, 10.0);

    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
}

#[test]
fn a_press_on_a_run_with_no_tap_or_beside_the_text_does_nothing_and_is_not_taken() {
    let log = Rc::default();
    let mut window = tappable(&log);

    // On "cc", past the end of the line, and under the text.
    for (x, y) in [(150.0, 10.0), (300.0, 10.0), (20.0, 60.0)] {
        window.click(x, y);
    }

    assert!(log.borrow().is_empty());
}

#[test]
fn text_with_no_taps_has_no_handler_and_text_with_one_has() {
    let none = Window::sized(StyledText::new(["aaaa", "bbbb"]), 400.0, 100.0);
    let log = Rc::default();
    let some = tappable(&log);

    assert!(none.targets_at(10.0, 10.0).is_empty());
    assert!(!some.targets_at(10.0, 10.0).is_empty());
}

#[test]
fn a_press_on_a_run_with_a_tap_is_taken_and_one_on_any_other_text_goes_to_the_view_around() {
    let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (first, outer) = (log.clone(), log.clone());
    let mut window = Window::sized(
        StyledText::new([
            TextRun::new("aaaaaaaa").on_tap(move || first.borrow_mut().push("tap")),
            TextRun::new("cc"),
        ])
        .into_view()
        .on_click(move |_| outer.borrow_mut().push("around")),
        400.0,
        100.0,
    );

    window.click(20.0, 10.0);
    window.click(75.0, 10.0);

    assert_eq!(*log.borrow(), ["tap", "around"]);
}

const RED: Color = Color::new(1.0, 0.0, 0.0, 1.0);

/// "ab ", a run of two characters that a red square stands for, and " cd".
fn with_attachment(size: Option<f32>) -> StyledText {
    let mut run = TextRun::new("XX").attachment(elg_ui::Rectangle.fill(RED));

    if let Some(size) = size {
        run = run.attachment_size(size);
    }

    StyledText::new([TextRun::new("ab "), run, TextRun::new(" cd")])
}

/// The rectangles in red that were painted.
fn reds(commands: &[Command]) -> Vec<Rect> {
    rects(commands)
        .iter()
        .filter(|rect| rect.fill == ShapeStyle::Color(RED))
        .map(|rect| rect.rect)
        .collect()
}

#[test]
fn an_attachment_is_a_square_of_its_size_in_the_middle_of_the_line_where_its_text_would_be() {
    let environment = environment_with_fonts();
    let shown = Shown::new(&with_attachment(None).into_view(), environment.clone());
    let commands = shown.commands(None);
    let red = reds(&commands);
    let library = test_fonts().library().clone();
    let font = test_fonts()
        .resolve(&Font::platform(15.0, Weight::Regular))
        .unwrap();
    let before = library.shape(font, "ab ", 15.0).unwrap().width();
    let side = 1.25 * 15.0;
    let line = shown.size(None).height;

    assert_eq!(red.len(), 1, "{commands:?}");
    assert!(near(red[0].x, before), "{:?}", red[0]);
    assert!(near(red[0].width, side) && near(red[0].height, side));
    assert!(near(red[0].y, (line - side) / 2.0));
    // The room is the square's, whatever the text it stands for was.
    let plain = Shown::new(&StyledText::new(["ab XX cd"]).into_view(), environment).size(None);

    assert!(shown.size(None).width < plain.width + side);
}

#[test]
fn the_attachment_goes_where_the_text_wraps_and_is_drawn_after_the_text() {
    let shown = Shown::new(&with_attachment(None).into_view(), environment_with_fonts());
    let line = shown.size(None).height;
    // Room for "ab " and not for the square after it.
    let commands = shown.commands(Some(35.0));
    let red = reds(&commands);

    assert_eq!(red.len(), 1);
    assert!(red[0].y > line, "{:?}", red[0]);

    let last_glyphs = commands
        .iter()
        .rposition(|command| matches!(command, Command::Glyphs(_)))
        .unwrap();
    let attachment = commands
        .iter()
        .position(
            |command| matches!(command, Command::Rect(rect) if rect.fill == ShapeStyle::Color(RED)),
        )
        .unwrap();

    assert!(last_glyphs < attachment);
}

#[test]
fn a_tap_on_an_attachment_is_a_tap_of_its_run() {
    let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let tapped = log.clone();
    let run = TextRun::new("XX")
        .attachment(elg_ui::Rectangle.fill(RED))
        .on_tap(move || tapped.borrow_mut().push("tapped"));
    let mut window = Window::sized(
        StyledText::new([TextRun::new("ab "), run, TextRun::new(" cd")]),
        400.0,
        100.0,
    );

    // The square begins after "ab " (about 25 points) and is 18.75 across.
    window.click(35.0, 10.0);

    assert_eq!(*log.borrow(), ["tapped"]);
}

#[test]
fn a_size_that_is_not_a_number_is_the_default_and_a_huge_one_is_held() {
    for size in [f32::NAN, f32::INFINITY, 1.0e9] {
        let shown = Shown::new(
            &with_attachment(Some(size)).into_view(),
            environment_with_fonts(),
        );
        let red = reds(&shown.commands(None));

        assert_eq!(red.len(), 1, "{size}");
        assert!(red[0].width <= 32.0 * 15.0 + 0.01, "{size}");
    }

    // A negative size is no room at all, and nothing to draw in it.
    let none = Shown::new(
        &with_attachment(Some(-4.0)).into_view(),
        environment_with_fonts(),
    );

    assert!(reds(&none.commands(None)).is_empty());

    let shown = Shown::new(
        &with_attachment(Some(f32::NAN)).into_view(),
        environment_with_fonts(),
    );

    assert!(near(reds(&shown.commands(None))[0].width, 18.75));
}

#[test]
fn what_is_in_the_place_of_text_hears_the_press_before_the_text_does() {
    let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (tapped, inside) = (log.clone(), log.clone());
    let run = TextRun::new("XX")
        .attachment(
            elg_ui::Rectangle
                .fill(RED)
                .on_click(move |_| inside.borrow_mut().push("attachment")),
        )
        .on_tap(move || tapped.borrow_mut().push("run"));
    let mut window = Window::sized(
        StyledText::new([TextRun::new("ab "), run, TextRun::new(" cd")]),
        400.0,
        100.0,
    );

    window.click(35.0, 10.0);

    assert_eq!(*log.borrow(), ["attachment"]);
}

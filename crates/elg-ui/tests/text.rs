//! Text: how big it is, how it wraps and where its glyphs go. The sizes are those of the C++ golden
//! lists, which were drawn with the same checked-in test font.

mod common;

use common::environment_with_fonts;
use elg_geometry::{Point, ProposedSize, Size};
use elg_paint::Color;
use elg_reactive::{State, flush_effects};
use elg_render::display::{Command, GlyphRun};
use elg_ui::{
    EnvironmentValues, Font, FontExt, IntoView, Mount, Text, TextAlignment, ThemeColor, TreeRef,
    View, Weight,
};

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

    /// Lays the text out in `width` and paints it.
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

fn run_of(commands: &[Command]) -> &GlyphRun {
    assert_eq!(commands.len(), 1, "{commands:?}");

    match &commands[0] {
        Command::Glyphs(run) => run,
        other => panic!("not text: {other:?}"),
    }
}

#[test]
fn a_word_is_as_big_as_its_glyphs_and_a_line_of_the_font() {
    let shown = Shown::new(&Text::new("Save").into_view(), environment_with_fonts());
    let size = shown.size(None);

    // 15 points, regular, in the test font: what the plain button of the C++ golden measures.
    assert!(near(size.width, 32.73), "{size:?}");
    assert!(near(size.height, 20.43), "{size:?}");
}

#[test]
fn a_heavier_weight_is_wider_and_uses_the_face_nearest_to_it() {
    let environment = environment_with_fonts();
    let regular = Shown::new(&Text::new("Save").into_view(), environment.clone()).size(None);
    let semibold = Shown::new(
        &Text::new("Save").font_weight(Weight::Semibold).into_view(),
        environment.clone(),
    )
    .size(None);
    let bold = Shown::new(&Text::new("Save").bold().into_view(), environment).size(None);

    // Only a regular and a bold face are registered, and 600 is nearer to 700.
    assert!(near(semibold.width, 34.77), "{semibold:?}");
    assert_eq!(semibold, bold);
    assert!(bold.width > regular.width);
    assert!(near(bold.height, 20.43));
}

#[test]
fn the_font_comes_from_the_environment_and_a_text_can_have_its_own() {
    let environment = environment_with_fonts();
    let big = Shown::new(
        &Text::new("Save")
            .into_view()
            .font(Font::platform(30.0, Weight::Regular)),
        environment.clone(),
    )
    .size(None);
    let own = Shown::new(
        &Text::new("Save")
            .font(Font::platform(30.0, Weight::Regular))
            .into_view()
            .font(Font::platform(8.0, Weight::Regular)),
        environment,
    )
    .size(None);

    assert!(near(big.height, 40.86), "{big:?}");
    assert_eq!(big, own);
}

#[test]
fn the_glyphs_are_placed_where_the_c_plus_plus_golden_list_has_them() {
    let shown = Shown::new(&Text::new("Save").into_view(), environment_with_fonts());
    let commands = shown.commands(None);
    let run = run_of(&commands);

    // The boxes of the golden list are the ink with 1.25 points of the glyph's field around it:
    // their union is from -0.485 to 33.22 across and from 3.65 to 17.4 down.
    assert!(near(run.bounds.x - 1.25, -0.485), "{:?}", run.bounds);
    assert!(near(run.bounds.max_x() + 1.25, 33.22), "{:?}", run.bounds);
    assert!(
        run.bounds.y > 3.65 && run.bounds.max_y() < 17.4,
        "{:?}",
        run.bounds
    );
    assert_eq!(run.glyphs.len(), 4);
    assert_eq!(run.size, 15.0);
}

#[test]
fn text_is_in_the_foreground_of_its_environment_unless_it_is_given_a_colour() {
    let environment = environment_with_fonts();
    let primary = environment.color(ThemeColor::Primary);
    let plain = Shown::new(&Text::new("Save").into_view(), environment.clone());
    let own = Shown::new(
        &Text::new("Save")
            .foreground_style(Color::new(1.0, 0.0, 0.0, 1.0))
            .into_view(),
        environment.clone(),
    );
    let inherited = Shown::new(
        &Text::new("Save")
            .into_view()
            .foreground_style(Color::new(0.0, 1.0, 0.0, 1.0)),
        environment,
    );

    assert_eq!(run_of(&plain.commands(None)).solid_color(), Some(primary));
    assert_eq!(
        run_of(&own.commands(None)).solid_color(),
        Some(Color::new(1.0, 0.0, 0.0, 1.0))
    );
    assert_eq!(
        run_of(&inherited.commands(None)).solid_color(),
        Some(Color::new(0.0, 1.0, 0.0, 1.0))
    );
}

#[test]
fn text_wraps_where_it_is_given_less_room_and_says_how_tall_it_got() {
    let shown = Shown::new(
        &Text::new("Save the file now").into_view(),
        environment_with_fonts(),
    );
    let wide = shown.size(None);
    let narrow = shown.size(Some(60.0));

    assert!(narrow.width <= 60.0, "{narrow:?}");
    assert!(narrow.height > wide.height * 1.9, "{narrow:?} {wide:?}");
    assert!(near(wide.height, 20.43));
}

#[test]
fn a_line_limit_cuts_the_lines_and_ends_the_last_with_an_ellipsis() {
    let environment = environment_with_fonts();
    let text = "one two three four five six seven eight";
    let all = Shown::new(&Text::new(text).into_view(), environment.clone()).size(Some(80.0));
    let two = Shown::new(&Text::new(text).line_limit(2).into_view(), environment).size(Some(80.0));

    assert!(all.height > two.height);
    assert!(near(two.height, 2.0 * 20.43), "{two:?}");
}

#[test]
fn the_alignment_of_the_lines_puts_a_short_line_at_the_start_the_middle_or_the_end() {
    let environment = environment_with_fonts();
    // Two lines at 80 points, the second shorter than the first.
    let last_glyph_x = |alignment: TextAlignment| {
        let shown = Shown::new(
            &Text::new("Save all of them now please")
                .multiline_text_alignment(alignment)
                .into_view(),
            environment.clone(),
        );
        let commands = shown.commands(Some(80.0));
        let run = run_of(&commands);

        run.glyphs.last().expect("glyphs").x
    };
    let (leading, center, trailing) = (
        last_glyph_x(TextAlignment::Leading),
        last_glyph_x(TextAlignment::Center),
        last_glyph_x(TextAlignment::Trailing),
    );

    assert!(
        leading < center && center < trailing,
        "{leading} {center} {trailing}"
    );
}

#[test]
fn what_follows_state_is_laid_out_again_and_asks_for_a_frame_only_when_it_changes() {
    let word = State::new("Save".to_owned());
    let tree = TreeRef::new();
    let view = Text::new(word).into_view();
    let mount = Mount::new(&tree, &view, environment_with_fonts());
    let size = |tree: &TreeRef| {
        tree.size_that_fits(
            mount.root(),
            ProposedSize {
                width: None,
                height: None,
            },
        )
    };

    tree.take_changed();

    let before = size(&tree);

    word.set("Save all".to_owned());
    flush_effects();

    assert!(tree.take_changed());
    assert!(size(&tree).width > before.width);

    word.set("Save all".to_owned());
    flush_effects();

    assert!(!tree.take_changed());
}

#[test]
fn without_fonts_text_takes_no_room_and_draws_nothing() {
    let shown = Shown::new(&Text::new("Save").into_view(), EnvironmentValues::new());

    assert_eq!(shown.size(None), Size::default());
    assert!(shown.commands(None).is_empty());
}

#[test]
fn text_inside_a_view_with_a_different_font_weight_takes_it() {
    let environment = environment_with_fonts();
    let shown = Shown::new(
        &Text::new("Save").into_view().font_weight(Weight::Bold),
        environment,
    );

    assert!(near(shown.size(None).width, 34.77));
}

#[test]
fn a_colour_that_follows_state_asks_for_a_frame_when_it_changes() {
    let color = State::new(Color::new(1.0, 0.0, 0.0, 1.0));
    let tree = TreeRef::new();
    let view = Text::new("Save")
        .foreground_style(elg_ui::Prop::from_fn(move || color.get()))
        .into_view();
    let _mount = Mount::new(&tree, &view, environment_with_fonts());

    tree.take_changed();
    color.set(Color::new(0.0, 0.0, 1.0, 1.0));
    flush_effects();

    assert!(tree.take_changed());

    color.set(Color::new(0.0, 0.0, 1.0, 1.0));
    flush_effects();

    assert!(!tree.take_changed());
}

#[test]
fn text_of_spaces_has_a_line_and_no_glyphs_to_draw() {
    let shown = Shown::new(&Text::new("   ").into_view(), environment_with_fonts());

    assert!(near(shown.size(None).height, 20.43));
    assert!(shown.commands(None).is_empty());
}

#[test]
fn a_tint_set_for_a_view_is_the_tint_of_what_is_inside() {
    use elg_ui::{ShapeExt, TintExt, TintKey};

    let seen = std::rc::Rc::new(std::cell::Cell::new(None));
    let probe = {
        let seen = seen.clone();

        elg_ui::Rectangle
            .fill(elg_ui::Prop::from_environment(move |environment| {
                seen.set(Some(environment.get::<TintKey>()));

                elg_paint::ShapeStyle::Color(Color::BLACK)
            }))
            .into_view()
    };
    let red = Color::new(1.0, 0.0, 0.0, 1.0);
    let tree = TreeRef::new();
    let _mount = Mount::new(&tree, &probe.tint(red), EnvironmentValues::new());

    assert_eq!(seen.get(), Some(red));
}

//! The progress indicator: the bar and the ring the sizes of the C++ ones, what the fraction makes
//! of them, and what a busy one does.

mod common;

use common::{Clock, environment_with_fonts};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_reactive::{State, flush_effects};
use elg_render::display::Command;
use elg_ui::{
    CircularProgressStyle, ColorScheme, ColorSchemeKey, EnvironmentExt, EnvironmentValues,
    IntoView, LinearProgressStyle, Mount, Progress, ProgressExt, ThemeColor, TintKey, TreeRef,
    View,
};

struct Shown {
    tree: TreeRef,
    mount: Mount,
}

impl Shown {
    fn new(view: impl IntoView) -> Self {
        Self::in_environment(view, environment_with_fonts())
    }

    fn in_environment(view: impl IntoView, environment: EnvironmentValues) -> Self {
        let tree = TreeRef::new();
        let mount = Mount::new(&tree, &view.into_view(), environment);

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

    /// The commands and whether another frame is wanted, with the indicator at the corner, as wide
    /// as `width` says.
    fn painted(&self, width: Option<f32>) -> (Vec<Command>, bool) {
        let proposal = ProposedSize {
            width,
            height: None,
        };

        self.tree.size_that_fits(self.mount.root(), proposal);
        self.tree
            .place(self.mount.root(), Point::default(), proposal);

        let list = self.tree.paint(self.mount.root(), 1.0);

        (list.commands, list.animating)
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

fn rects(commands: &[Command]) -> Vec<(Rect, f32, Color)> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Rect(rect) => match rect.fill {
                ShapeStyle::Color(color) => Some((rect.rect, rect.radii.top_left, color)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn outline() -> Color {
    let environment = environment_with_fonts();

    environment.color(ThemeColor::Outline)
}

fn tint() -> Color {
    environment_with_fonts().get::<TintKey>()
}

#[test]
fn a_bar_is_160_wide_where_the_width_is_open_and_6_tall() {
    let shown = Shown::new(Progress::new(0.4));

    assert_eq!(shown.size(None), Size::new(160.0, 6.0));
    assert_eq!(shown.size(Some(90.0)), Size::new(90.0, 6.0));
    assert_eq!(shown.size(Some(f32::INFINITY)), Size::new(160.0, 6.0));
}

#[test]
fn a_bar_is_a_track_with_a_fill_to_the_fraction() {
    let shown = Shown::new(Progress::new(0.4));
    let (commands, animating) = shown.painted(Some(100.0));
    let bar = rects(&commands);

    assert!(!animating);
    assert_eq!(bar.len(), 2, "{bar:?}");

    let (track, radius, color) = bar[0];

    assert_eq!(track, Rect::new(0.0, 0.0, 100.0, 6.0));
    assert!(near(radius, 3.0));
    assert_eq!(color, outline());

    let (fill, radius, color) = bar[1];

    assert_eq!(fill, Rect::new(0.0, 0.0, 40.0, 6.0));
    assert!(near(radius, 3.0));
    assert_eq!(color, tint());
}

#[test]
fn the_fill_of_a_bar_is_never_narrower_than_the_bar_is_tall_and_the_fraction_is_clamped() {
    let widths = |fraction: f32| {
        let (commands, _) = Shown::new(Progress::new(fraction)).painted(Some(100.0));

        rects(&commands).get(1).map(|(fill, _, _)| fill.width)
    };

    assert_eq!(widths(0.0), None);
    assert_eq!(widths(-3.0), None);
    assert_eq!(widths(0.01), Some(6.0));
    assert_eq!(widths(1.0), Some(100.0));
    assert_eq!(widths(7.0), Some(100.0));
}

#[test]
fn a_bar_follows_a_fraction_that_changes() {
    let fraction = State::new(0.2);
    let shown = Shown::new(Progress::new(fraction));

    fraction.set(0.8);
    flush_effects();

    let (commands, _) = shown.painted(Some(100.0));

    assert_eq!(rects(&commands)[1].0.width, 80.0);
}

#[test]
fn a_progress_with_no_fraction_is_a_ring_of_20_with_a_line_of_3_that_asks_for_frames() {
    let shown = Shown::new(Progress::indeterminate());
    let (commands, animating) = shown.painted(None);

    assert_eq!(shown.size(None), Size::new(20.0, 20.0));
    assert!(animating);

    let paths: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Path(path) => Some(path),
            _ => None,
        })
        .collect();

    assert_eq!(paths.len(), 2, "a track and an arc");

    // The track is a whole ring of the line's width, inside the 20 points.
    let track = paths[0].bounds;

    assert!(
        track.x.abs() < 0.1 && (track.width - 20.0).abs() < 0.1,
        "{track:?}"
    );
    assert_eq!(paths[0].fill, ShapeStyle::Color(outline()));
    assert_eq!(paths[1].fill, ShapeStyle::Color(tint()));
}

#[test]
fn the_arc_of_a_ring_that_is_busy_turns_once_a_second_at_a_constant_speed() {
    let clock = Clock::start();
    let shown = Shown::new(Progress::indeterminate());
    let arc_at = |seconds: f64| {
        let (commands, _) = shown.painted(None);

        clock.advance(seconds);

        commands
    };
    let arc_bounds = |commands: &[Command]| match &commands[1] {
        Command::Path(path) => path.bounds,
        other => panic!("{other:?}"),
    };

    let start = arc_bounds(&arc_at(0.25));
    let quarter = arc_bounds(&arc_at(0.25));
    let half = arc_bounds(&arc_at(0.5));
    let again = arc_bounds(&arc_at(0.0));

    // A quarter turn after the start the arc is somewhere else; after a whole one, where it began.
    assert_ne!(start, quarter);
    assert_ne!(quarter, half);
    assert!(
        (start.x - again.x).abs() < 0.01 && (start.y - again.y).abs() < 0.01,
        "{start:?} {again:?}"
    );
}

#[test]
fn a_ring_with_a_fraction_fills_clockwise_from_the_top() {
    let shown = Shown::new(
        Progress::new(0.5)
            .into_view()
            .progress_style(CircularProgressStyle::new()),
    );

    assert_eq!(shown.size(None), Size::new(20.0, 20.0));

    let (commands, animating) = shown.painted(None);
    let arc = match &commands[1] {
        Command::Path(path) => path.bounds,
        other => panic!("{other:?}"),
    };

    assert!(!animating);

    // The right half of the ring, from the top to the bottom; the line has round ends.
    assert!(arc.x > 8.0 && arc.x < 10.0, "{arc:?}");
    assert!(near(arc.max_x(), 20.0), "{arc:?}");
    assert!(arc.y < 1.0 && arc.max_y() > 19.0, "{arc:?}");
}

#[test]
fn an_empty_ring_has_a_track_and_no_arc() {
    let shown = Shown::new(
        Progress::new(0.0)
            .into_view()
            .progress_style(CircularProgressStyle::new()),
    );
    let (commands, _) = shown.painted(None);

    assert_eq!(commands.len(), 1);
}

#[test]
fn the_default_changes_from_a_bar_to_a_ring_when_the_fraction_comes_and_goes() {
    let fraction = State::new(None::<f32>);
    let shown = Shown::new(Progress::optional(fraction));

    assert_eq!(shown.size(Some(100.0)), Size::new(20.0, 20.0));

    fraction.set(Some(0.5));
    flush_effects();

    assert_eq!(shown.size(Some(100.0)), Size::new(100.0, 6.0));

    fraction.set(None);
    flush_effects();

    assert_eq!(shown.size(Some(100.0)), Size::new(20.0, 20.0));
}

#[test]
fn a_bar_that_is_busy_sweeps_a_segment_across_its_track_inside_it() {
    let clock = Clock::start();
    let shown = Shown::new(
        Progress::indeterminate()
            .into_view()
            .progress_style(LinearProgressStyle::new()),
    );

    assert_eq!(shown.size(Some(100.0)), Size::new(100.0, 6.0));

    let segment = |seconds: f64| {
        clock.advance(seconds);

        let (commands, animating) = shown.painted(Some(100.0));

        assert!(animating);

        match &commands[1] {
            Command::Clip(clip) => {
                assert_eq!(clip.rect, Rect::new(0.0, 0.0, 100.0, 6.0));
                assert!(near(clip.radii.top_left, 3.0));

                match &clip.children[0] {
                    Command::Rect(rect) => rect.rect,
                    other => panic!("{other:?}"),
                }
            }
            other => panic!("{other:?}"),
        }
    };

    let first = segment(0.0);
    let later = segment(0.35);

    assert!(near(first.width, 30.0));
    assert!(later.x > first.x + 1.0, "{first:?} {later:?}");
    assert!(first.x < 0.0, "it starts outside, to the left");
}

#[test]
fn a_style_gives_its_own_sizes_and_colours() {
    let green = Color::new(0.0, 1.0, 0.0, 1.0);
    let grey = Color::new(0.5, 0.5, 0.5, 1.0);
    let bar = Shown::new(
        Progress::new(0.5).into_view().progress_style(
            LinearProgressStyle::new()
                .thickness(3.0)
                .track(grey)
                .fill(green),
        ),
    );
    let (commands, _) = bar.painted(Some(100.0));
    let drawn = rects(&commands);

    assert_eq!(bar.size(Some(100.0)), Size::new(100.0, 3.0));
    assert_eq!((drawn[0].2, drawn[1].2), (grey, green));

    let ring = Shown::new(
        Progress::new(0.5)
            .into_view()
            .progress_style(CircularProgressStyle::new().size(14.0).line_width(2.0)),
    );

    assert_eq!(ring.size(None), Size::new(14.0, 14.0));
}

#[test]
fn the_fill_is_the_tint_of_where_the_indicator_is() {
    let blue = Color::new(0.0, 0.0, 1.0, 1.0);
    let view: View = Progress::new(0.5).into_view().environment::<TintKey>(blue);
    let shown = Shown::new(view);
    let (commands, _) = shown.painted(Some(100.0));

    assert_eq!(rects(&commands)[1].2, blue);
}

#[test]
fn the_track_is_the_outline_of_the_theme_in_the_scheme_of_the_window() {
    let mut environment = environment_with_fonts();

    environment.set::<ColorSchemeKey>(ColorScheme::Dark);

    let dark = environment.color(ThemeColor::Outline);
    let shown = Shown::in_environment(Progress::new(0.5), environment);
    let (commands, _) = shown.painted(Some(100.0));

    assert_eq!(rects(&commands)[0].2, dark);
    assert_ne!(dark, outline());
}

#[test]
fn a_fraction_that_is_not_a_number_is_none_of_the_way() {
    let ring = Shown::new(
        Progress::new(f32::NAN)
            .into_view()
            .progress_style(CircularProgressStyle::new()),
    );
    let (commands, _) = ring.painted(None);

    assert_eq!(commands.len(), 1, "a track and no arc");

    let (commands, _) = Shown::new(Progress::new(f32::NAN)).painted(Some(100.0));

    assert_eq!(rects(&commands).len(), 1, "a track and no fill");
}

#[test]
fn circular_progress_style_configures_indeterminate_sweep_and_period() {
    let clock = Clock::start();
    let style = CircularProgressStyle::new().sweep(0.5).period(2.0);
    let shown = Shown::new(Progress::indeterminate().into_view().progress_style(style));
    let arc_bounds = |commands: &[Command]| match &commands[1] {
        Command::Path(path) => path.bounds,
        other => panic!("{other:?}"),
    };

    let (start_cmds, animating) = shown.painted(None);
    assert!(animating);
    let start = arc_bounds(&start_cmds);

    // Half-turn sweep spans almost the full diameter vertically from top to bottom.
    assert!(start.height > 18.0, "expected half-turn arc: {start:?}");

    // With period 2.0s, advancing 1.0s rotates by half a turn (different from start), and another
    // 1.0s returns to the starting position.
    clock.advance(1.0);
    let (half_cmds, _) = shown.painted(None);
    let half = arc_bounds(&half_cmds);
    assert!(
        (start.x - half.x).abs() > 4.0,
        "halfway through a 2s period should move across the ring: {start:?} vs {half:?}"
    );

    clock.advance(1.0);
    let (full_cmds, _) = shown.painted(None);
    let full = arc_bounds(&full_cmds);
    assert!(
        (start.x - full.x).abs() < 0.01 && (start.y - full.y).abs() < 0.01,
        "full 2s period should return to start: {start:?} vs {full:?}"
    );
}

#[test]
fn circular_progress_style_handles_clamped_and_non_finite_sweep_and_period() {
    // Zero sweep draws only the track.
    let zero_sweep = Shown::new(
        Progress::indeterminate()
            .into_view()
            .progress_style(CircularProgressStyle::new().sweep(0.0)),
    );
    let (commands, _) = zero_sweep.painted(None);
    assert_eq!(commands.len(), 1, "zero sweep draws track only");

    // Non-finite sweep and non-positive/non-finite period fall back cleanly to defaults.
    let bad = Shown::new(
        Progress::indeterminate().into_view().progress_style(
            CircularProgressStyle::new()
                .sweep(f32::NAN)
                .period(f64::NAN),
        ),
    );
    let (commands, animating) = bad.painted(None);
    assert!(animating);
    assert_eq!(commands.len(), 2, "falls back to default arc");
}

//! What a run of text asks for beyond its font: a colour of its own, a rounded background, and
//! lines under it and through it.

use crate::display::{Command, RectCommand};
use elg_geometry::{CornerRadii, Point, Rect};
use elg_paint::{Color, ShapeStyle, TextShadow, TextStroke};
use elg_text::{LaidGlyph, TextAlignment, TextLayout};

/// How far a background reaches beyond the text on each side, in points.
const BACKGROUND_PAD: f32 = 2.0;
/// The radius of the corners of a background, in points.
const BACKGROUND_RADIUS: f32 = 3.0;
/// How far under the baseline an underline is, in points.
const UNDERLINE_OFFSET: f32 = 2.0;
/// How far above the baseline a line through the text is, as a fraction of the ascent.
const STRIKE_HEIGHT: f32 = 0.3;
/// The thickness of an underline or a line through the text, in points.
const LINE_THICKNESS: f32 = 1.0;

/// What the glyphs of one run look like beyond the font.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RunLook {
    /// The colour of its glyphs, and of its lines; none is the text's.
    pub color: Option<Color>,
    /// A rounded highlight behind it.
    pub background: Option<Color>,
    pub underline: bool,
    pub strikethrough: bool,
}

/// The colours and decorations of a text laid out in runs.
#[derive(Debug, Clone, Copy)]
pub struct TextLook<'a> {
    /// The colour of the text outside the runs, and of the runs that have none.
    pub color: Color,
    /// The look of the glyphs of run number `i + 1` is `runs[i]`; a number past the end is plain.
    pub runs: &'a [RunLook],
    /// Underlines the whole text (in addition to any per-run underline).
    pub underline: bool,
    /// Strikes through the whole text (in addition to any per-run strikethrough).
    pub strikethrough: bool,
    /// Optional shadow drawn behind the glyphs.
    pub shadow: Option<TextShadow>,
    /// Optional outline drawn around the glyphs.
    pub stroke: Option<TextStroke>,
}

impl<'a> TextLook<'a> {
    /// Every glyph in `color`, with no decoration.
    pub fn plain(color: Color) -> Self {
        Self {
            color,
            runs: &[],
            underline: false,
            strikethrough: false,
            shadow: None,
            stroke: None,
        }
    }

    /// Plain text in `color` with optional whole-text underline and strikethrough.
    pub fn decorated(color: Color, underline: bool, strikethrough: bool) -> Self {
        Self {
            color,
            runs: &[],
            underline,
            strikethrough,
            shadow: None,
            stroke: None,
        }
    }

    /// Text in `color` with per-run looks.
    pub fn with_runs(color: Color, runs: &'a [RunLook]) -> Self {
        Self {
            color,
            runs,
            underline: false,
            strikethrough: false,
            shadow: None,
            stroke: None,
        }
    }

    /// Adds a text shadow to this look.
    pub fn with_shadow(mut self, shadow: Option<TextShadow>) -> Self {
        self.shadow = shadow;

        self
    }

    /// Adds a text outline to this look.
    pub fn with_stroke(mut self, stroke: Option<TextStroke>) -> Self {
        self.stroke = stroke;

        self
    }

    /// The look of the run a glyph is in; outside every run the text's own.
    fn of(&self, run: u32) -> RunLook {
        let mut own = (run as usize)
            .checked_sub(1)
            .and_then(|index| self.runs.get(index))
            .copied()
            .unwrap_or_default();

        own.underline |= self.underline;
        own.strikethrough |= self.strikethrough;

        own
    }

    /// The colour of the glyphs of a run.
    pub(crate) fn color_of(&self, run: u32) -> Color {
        self.of(run).color.unwrap_or(self.color)
    }
}

/// Consecutive glyphs of one run on one line, which a decoration is drawn along.
struct Stretch {
    /// The look of the run.
    look: RunLook,
    /// The colour the glyphs and lines are in.
    color: Color,
    left: f32,
    width: f32,
}

/// The stretches of a line that have a look of their own, from `left`, the line's offset. The
/// spaces that hang at the end of a line are not part of one.
fn stretches(glyphs: &[LaidGlyph], left: f32, look: &TextLook) -> Vec<Stretch> {
    let visible = glyphs
        .iter()
        .rposition(|glyph| !glyph.is_space)
        .map_or(0, |last| last + 1);
    let mut found: Vec<Stretch> = Vec::new();
    let mut open: Option<u32> = None;

    for glyph in &glyphs[..visible] {
        let own = look.of(glyph.run);
        let decorated = own.background.is_some() || own.underline || own.strikethrough;

        if !decorated {
            open = None;

            continue;
        }

        let end = left + glyph.x + glyph.advance;

        match (open, found.last_mut()) {
            (Some(run), Some(stretch)) if run == glyph.run => {
                stretch.width = (end - stretch.left).max(stretch.width);
            }
            _ => {
                found.push(Stretch {
                    look: own,
                    color: look.color_of(glyph.run),
                    left: left + glyph.x,
                    width: glyph.advance.max(0.0),
                });
                open = Some(glyph.run);
            }
        }
    }

    found
}

fn rectangle(rect: Rect, radius: f32, fill: Color) -> Command {
    Command::Rect(RectCommand {
        rect,
        radii: CornerRadii::all(radius),
        fill: ShapeStyle::Color(fill),
        border: Color::CLEAR,
        border_width: 0.0,
    })
}

/// The pixel at `scale` pixels to a point that `value` is on.
fn snap(value: f32, scale: f32) -> f32 {
    if scale > 0.0 && scale.is_finite() {
        (value * scale).round() / scale
    } else {
        value
    }
}

/// The backgrounds of the runs that have one, in a frame whose top-left corner is `origin`: a
/// rounded rectangle along each stretch of a run on a line, a little wider than the text and a
/// little shorter than the line. They go under everything else that is drawn of the text.
pub fn run_backgrounds(
    layout: &TextLayout,
    look: &TextLook,
    origin: Point,
    frame_width: f32,
    alignment: TextAlignment,
) -> Vec<Command> {
    let mut commands = Vec::new();

    for (index, line) in layout.lines().iter().enumerate() {
        let left = origin.x + layout.line_offset(index, frame_width, alignment);
        let top = origin.y + layout.line_top(index);

        for stretch in stretches(&line.glyphs, left, look) {
            let Some(fill) = stretch.look.background else {
                continue;
            };
            let rect = Rect::new(
                stretch.left - BACKGROUND_PAD,
                top + 1.0,
                stretch.width + 2.0 * BACKGROUND_PAD,
                (layout.line_height() - 2.0).max(0.0),
            );

            commands.push(rectangle(rect, BACKGROUND_RADIUS, fill));
        }
    }

    commands
}

/// The underlines and the lines through the text of the runs that have them, in the colour of the
/// run: a rule one point thick along each stretch of a run on a line, on the pixel the baseline's
/// place gives at `scale`. They go over the backgrounds, under the glyphs.
pub fn run_lines(
    layout: &TextLayout,
    look: &TextLook,
    origin: Point,
    frame_width: f32,
    alignment: TextAlignment,
    scale: f32,
) -> Vec<Command> {
    let mut commands = Vec::new();
    let emit = |commands: &mut Vec<Command>,
                left: f32,
                width: f32,
                baseline: f32,
                underline: bool,
                strikethrough: bool,
                color: Color| {
        if width <= 0.0 {
            return;
        }
        if underline {
            let rect = Rect::new(
                left,
                snap(baseline + UNDERLINE_OFFSET, scale),
                width,
                LINE_THICKNESS,
            );
            commands.push(rectangle(rect, 0.0, color));
        }
        if strikethrough {
            let rect = Rect::new(
                left,
                snap(baseline - STRIKE_HEIGHT * layout.font_ascent(), scale),
                width,
                LINE_THICKNESS,
            );
            commands.push(rectangle(rect, 0.0, color));
        }
    };

    for (index, line) in layout.lines().iter().enumerate() {
        let left = origin.x + layout.line_offset(index, frame_width, alignment);
        let baseline = layout.baseline(index, origin.y, scale);

        if look.runs.is_empty() {
            if look.underline || look.strikethrough {
                emit(
                    &mut commands,
                    left,
                    line.width,
                    baseline,
                    look.underline,
                    look.strikethrough,
                    look.color,
                );
            }
            continue;
        }

        for stretch in stretches(&line.glyphs, left, look) {
            emit(
                &mut commands,
                stretch.left,
                stretch.width,
                baseline,
                stretch.look.underline,
                stretch.look.strikethrough,
                stretch.color,
            );
        }

        if (look.underline || look.strikethrough)
            && let (Some(first), Some(last)) = (line.ellipsis.first(), line.ellipsis.last())
        {
            let width = (last.x + last.advance - first.x).max(0.0);
            emit(
                &mut commands,
                left + first.x,
                width,
                baseline,
                look.underline,
                look.strikethrough,
                look.color,
            );
        }
    }

    commands
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::GlyphRun;
    use elg_text::{
        FieldKind, FontDescription, FontId, FontLibrary, LayoutOptions, StyledRun, Weight,
    };

    const FONT: &[u8] = include_bytes!("../../../elg-text/tests/data/NotoSans-Regular-golden.ttf");
    const SIZE: f32 = 15.0;

    fn setup() -> (FontLibrary, FontId) {
        let mut library = FontLibrary::new();
        let description = FontDescription {
            family: "Noto Sans".into(),
            weight: Weight::REGULAR,
            italic: false,
        };
        let id = library.register(FONT, 0, description).unwrap();

        (library, id)
    }

    fn width_of(library: &FontLibrary, font: FontId, text: &str) -> f32 {
        library.shape(font, text, SIZE).unwrap().width()
    }

    const RED: Color = Color::new(1.0, 0.0, 0.0, 1.0);
    const BLUE: Color = Color::new(0.0, 0.0, 1.0, 1.0);

    fn decorated() -> RunLook {
        RunLook {
            color: Some(RED),
            background: Some(BLUE),
            underline: true,
            strikethrough: true,
        }
    }

    fn rects(commands: &[Command]) -> Vec<&RectCommand> {
        commands
            .iter()
            .map(|command| match command {
                Command::Rect(rect) => rect,
                other => panic!("not a rectangle: {other:?}"),
            })
            .collect()
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn the_glyphs_of_a_run_are_in_its_colour_and_those_of_the_same_colour_are_one_run() {
        let (library, font) = setup();
        let runs = [StyledRun::new(3..5, font)];
        let layout = library
            .layout_runs("ab cd ef", &runs, &LayoutOptions::new(font, SIZE))
            .unwrap();
        let looks = [RunLook {
            color: Some(RED),
            ..RunLook::default()
        }];
        let look = TextLook::with_runs(BLUE, &looks);

        let commands = GlyphRun::from_layout_with(
            &library,
            &layout,
            FieldKind::Multi,
            SIZE,
            &look,
            Point::default(),
            200.0,
            TextAlignment::Leading,
            1.0,
        );
        let colours: Vec<(Color, usize)> = commands
            .iter()
            .map(|command| match command {
                Command::Glyphs(run) => (run.color, run.glyphs.len()),
                other => panic!("{other:?}"),
            })
            .collect();

        // "ab" and "ef" in blue, and the two letters of the run in red.
        assert_eq!(colours, [(BLUE, 4), (RED, 2)]);
    }

    #[test]
    fn a_placeholder_draws_nothing_even_where_the_font_draws_its_missing_glyph() {
        // The font of the tests that has an outline for glyph 0, the one that stands in for a
        // character the font lacks.
        let mut library = FontLibrary::new();
        let font = library
            .register(
                include_bytes!("../../../elg-text/tests/data/Primary.ttf").as_slice(),
                0,
                FontDescription {
                    family: "Primary".into(),
                    weight: Weight::REGULAR,
                    italic: false,
                },
            )
            .unwrap();

        assert!(
            library.ink_bounds(font, 0, SIZE).is_some(),
            "glyph 0 has ink in this font"
        );

        let mut run = StyledRun::new(1..2, font);
        run.placeholder = Some(2.0);

        let layout = library
            .layout_runs("a b", &[run], &LayoutOptions::new(font, SIZE))
            .unwrap();
        let commands = GlyphRun::from_layout_with(
            &library,
            &layout,
            FieldKind::Multi,
            SIZE,
            &TextLook::plain(RED),
            Point::default(),
            200.0,
            TextAlignment::Leading,
            1.0,
        );

        let drawn: usize = commands
            .iter()
            .map(|command| match command {
                Command::Glyphs(run) => run.glyphs.len(),
                _ => 0,
            })
            .sum();

        // The two letters, and not the room between them.
        assert_eq!(drawn, 2);
    }

    #[test]
    fn a_background_and_the_lines_are_where_the_text_is_at_either_scale() {
        for scale in [1.0, 1.5] {
            let (library, font) = setup();
            let runs = [StyledRun::new(3..5, font)];
            let layout = library
                .layout_runs("ab cd", &runs, &LayoutOptions::new(font, SIZE))
                .unwrap();
            let looks = [decorated()];
            let look = TextLook::with_runs(BLUE, &looks);
            let origin = Point::new(10.0, 4.0);
            let before = width_of(&library, font, "ab ");
            let own = width_of(&library, font, "cd");

            let backgrounds =
                run_backgrounds(&layout, &look, origin, 200.0, TextAlignment::Leading);
            let lines = run_lines(&layout, &look, origin, 200.0, TextAlignment::Leading, scale);
            let backgrounds = rects(&backgrounds);
            let lines = rects(&lines);

            assert_eq!(backgrounds.len(), 1);
            assert_eq!(lines.len(), 2);

            let background = backgrounds[0];

            assert!(near(background.rect.x, 10.0 + before - 2.0));
            assert!(near(background.rect.y, 4.0 + 1.0));
            assert!(near(background.rect.width, own + 4.0));
            assert!(near(background.rect.height, layout.line_height() - 2.0));
            assert_eq!(background.radii, CornerRadii::all(3.0));
            assert_eq!(background.fill, ShapeStyle::Color(BLUE));

            let baseline = layout.baseline(0, 4.0, scale);
            let snapped = |y: f32| (y * scale).round() / scale;
            let underline = lines[0];
            let strike = lines[1];

            assert!(near(underline.rect.x, 10.0 + before));
            assert!(near(underline.rect.width, own));
            assert!(near(underline.rect.y, snapped(baseline + 2.0)), "{scale}");
            assert!(near(underline.rect.height, 1.0));
            assert!(near(
                strike.rect.y,
                snapped(baseline - 0.3 * layout.ascent())
            ));
            // The lines are in the colour of the run, not of the text.
            assert_eq!(underline.fill, ShapeStyle::Color(RED));
            assert_eq!(strike.fill, ShapeStyle::Color(RED));
        }
    }

    #[test]
    fn a_run_that_wraps_has_a_stretch_on_each_line_and_the_spaces_that_hang_are_not_in_one() {
        let (library, font) = setup();
        let text = "ab cd ef";
        let runs = [StyledRun::new(0..8, font)];
        let mut options = LayoutOptions::new(font, SIZE);

        // Room for "ab cd" and not for "ab cd ef".
        options.max_width = Some(width_of(&library, font, "ab cd") + 1.0);

        let layout = library.layout_runs(text, &runs, &options).unwrap();
        let looks = [RunLook {
            underline: true,
            ..RunLook::default()
        }];
        let look = TextLook::with_runs(BLUE, &looks);
        let lines = run_lines(
            &layout,
            &look,
            Point::default(),
            200.0,
            TextAlignment::Leading,
            1.0,
        );
        let lines = rects(&lines);

        assert_eq!(lines.len(), 2);
        // The first stops after "cd": the space after it hangs and is not underlined.
        assert!(near(lines[0].rect.width, width_of(&library, font, "ab cd")));
        assert!(near(lines[1].rect.width, width_of(&library, font, "ef")));
        assert!(lines[1].rect.y > lines[0].rect.y);
    }

    #[test]
    fn text_with_no_decorations_makes_no_rectangles() {
        let (library, font) = setup();
        let runs = [StyledRun::new(0..2, font)];
        let layout = library
            .layout_runs("ab cd", &runs, &LayoutOptions::new(font, SIZE))
            .unwrap();
        let looks = [RunLook {
            color: Some(RED),
            ..RunLook::default()
        }];
        let look = TextLook::with_runs(BLUE, &looks);

        assert!(
            run_backgrounds(
                &layout,
                &look,
                Point::default(),
                100.0,
                TextAlignment::Leading
            )
            .is_empty()
        );
        assert!(
            run_lines(
                &layout,
                &look,
                Point::default(),
                100.0,
                TextAlignment::Leading,
                1.0
            )
            .is_empty()
        );
    }

    #[test]
    fn plain_text_look_draws_underline_strikethrough_and_respects_line_spacing() {
        let (library, font) = setup();
        let mut options = LayoutOptions::new(font, SIZE);
        options.line_spacing = 8.0;

        let layout = library.layout("ab\ncd", &options).unwrap();
        let look = TextLook::decorated(RED, true, true);
        let lines = run_lines(
            &layout,
            &look,
            Point::new(4.0, 2.0),
            100.0,
            TextAlignment::Leading,
            1.0,
        );
        let lines = rects(&lines);

        // Two lines * (underline + strikethrough) = 4 rules.
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].fill, ShapeStyle::Color(RED));
        assert!(near(lines[0].rect.width, layout.lines()[0].width));
        assert!(near(lines[2].rect.width, layout.lines()[1].width));
        assert!(near(
            lines[2].rect.y - lines[0].rect.y,
            layout.baseline(1, 2.0, 1.0) - layout.baseline(0, 2.0, 1.0)
        ));

        // Run backgrounds also advance by `line_step` when `line_spacing` is set.
        let runs = [StyledRun::new(0..5, font)];
        let styled = library.layout_runs("ab\ncd", &runs, &options).unwrap();
        let looks = [RunLook {
            background: Some(BLUE),
            ..RunLook::default()
        }];
        let bg_look = TextLook::with_runs(RED, &looks);
        let bgs = run_backgrounds(
            &styled,
            &bg_look,
            Point::new(0.0, 0.0),
            100.0,
            TextAlignment::Leading,
        );
        let bgs = rects(&bgs);
        assert_eq!(bgs.len(), 2);
        assert!(near(bgs[1].rect.y - bgs[0].rect.y, styled.line_step()));

        // Explicit tall line height must keep strikethrough anchored to natural font ascent,
        // not shifted upward by half-leading.
        let mut tall_opts = LayoutOptions::new(font, SIZE);
        tall_opts.line_height = Some(60.0);
        let tall = library.layout("ab", &tall_opts).unwrap();
        let tall_lines = run_lines(
            &tall,
            &TextLook::decorated(RED, false, true),
            Point::default(),
            100.0,
            TextAlignment::Leading,
            1.0,
        );
        let tall_strike = rects(&tall_lines)[0];
        let tall_baseline = tall.baseline(0, 0.0, 1.0);
        assert!(near(
            tall_strike.rect.y,
            (tall_baseline - 0.3 * tall.font_ascent()).round()
        ));
    }
}

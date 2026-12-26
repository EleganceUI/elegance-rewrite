//! Building a glyph run from a text layout.

use crate::display::{Command, GlyphRun, Image, ImageCommand, PathCommand, PlacedGlyph, TextLook};
use elg_geometry::{FillRule, Point, Rect};
use elg_paint::{
    Color, GradientStop, LinearGradient, RadialGradient, ShapeStyle, Stops, UnitPoint,
};
use elg_text::{
    BitmapGlyph, ColourColour, ColourFill, ColourPaint, ColourStop, FieldKind, FontId, FontLibrary,
    TextAlignment, TextLayout,
};
use std::sync::Arc;

impl GlyphRun {
    /// Places the glyphs of `layout` in a frame whose top-left corner is `origin` and which is
    /// `frame_width` wide, one baseline per line snapped to device pixels at `scale`, and returns
    /// what draws them.
    ///
    /// There is a [`Command::Glyphs`] for each font the plain glyphs are from, in the order the
    /// fonts first appear. After them come the commands of colour glyphs, each fill in its place:
    /// a fill of one colour is a run of glyphs from distance fields of one channel, and any other is
    /// a [`Command::Path`]. A colour of the font that is the colour of the text is `color`, and the
    /// opacity of `color` multiplies the opacity of every colour.
    ///
    /// The bounds of a run are the union of the outline boxes of its glyphs, so they hold all the
    /// ink however far a glyph overhangs its advance. Glyphs without an outline (spaces) are left
    /// out, and so there is no command for text of only those.
    #[allow(clippy::too_many_arguments)]
    pub fn from_layout(
        fonts: &FontLibrary,
        layout: &TextLayout,
        kind: FieldKind,
        size: f32,
        fill: impl Into<ShapeStyle>,
        origin: Point,
        frame_width: f32,
        alignment: TextAlignment,
        scale: f32,
    ) -> Vec<Command> {
        let look = TextLook::plain(fill);

        Self::from_layout_with(
            fonts,
            layout,
            kind,
            size,
            &look,
            origin,
            frame_width,
            alignment,
            scale,
        )
    }

    /// [`from_layout`](Self::from_layout) with a fill of its own for the glyphs of each run: the
    /// plain glyphs are grouped by font and fill, and the colours of colour glyphs that are the
    /// text's are derived from the fill of the run they are in. Placeholders, which are the room
    /// of something else, are not drawn.
    #[allow(clippy::too_many_arguments)]
    pub fn from_layout_with(
        fonts: &FontLibrary,
        layout: &TextLayout,
        kind: FieldKind,
        size: f32,
        look: &TextLook,
        origin: Point,
        frame_width: f32,
        alignment: TextAlignment,
        scale: f32,
    ) -> Vec<Command> {
        let size = if size.is_finite() { size.max(0.0) } else { 0.0 };
        let mut plain: Vec<Self> = Vec::new();
        let mut colour: Vec<Command> = Vec::new();

        for (index, line) in layout.lines().iter().enumerate() {
            let left = origin.x + layout.line_offset(index, frame_width, alignment);
            let baseline = layout.baseline(index, origin.y, scale);

            for glyph in line.glyphs.iter().chain(&line.ellipsis) {
                if glyph.placeholder {
                    continue;
                }

                let fill = look.fill_of(glyph.run);
                let color = fallback_color(&fill);
                let at = Point::new(left + glyph.x + glyph.x_offset, baseline - glyph.y_offset);

                if let Some(drawn) = fonts.colour_glyph(glyph.font, glyph.glyph) {
                    for layer_fill in &drawn.fills {
                        add_fill(
                            &mut colour,
                            fonts,
                            glyph.font,
                            layer_fill,
                            (size, color),
                            at,
                        );
                    }

                    continue;
                }

                if let Some(picture) = fonts.bitmap_glyph(glyph.font, glyph.glyph) {
                    colour.push(picture_command(&picture, size, color, at));

                    continue;
                }

                add(
                    &mut plain,
                    fonts,
                    (glyph.font, glyph.glyph),
                    (kind, size, fill.clone()),
                    at,
                    |runs| {
                        runs.iter()
                            .position(|run| run.font == glyph.font && run.fill == fill)
                    },
                );
            }
        }

        // When non-solid fills span multiple plain runs (e.g. fallback fonts), share the combined
        // ink bounds of runs with the same fill so gradients flow continuously across fonts.
        if plain.len() > 1 {
            for i in 0..plain.len() {
                if matches!(plain[i].fill, ShapeStyle::Color(_)) {
                    continue;
                }
                let mut combined = plain[i].bounds;
                for other in &plain {
                    if other.fill == plain[i].fill {
                        combined = combined.union(other.bounds);
                    }
                }
                plain[i].fill_bounds = Some(combined);
            }
        }

        let mut commands: Vec<Command> = plain.into_iter().map(Command::Glyphs).collect();

        commands.extend(colour);

        commands
    }
}

/// The images made of the pictures of glyphs, by the picture: the renderer keeps what it made of an
/// image for as long as the image is the same one, so a picture is made into one only once. An
/// image lives as long as its picture does, which the font library lets go of by its own budget; an
/// entry whose picture is gone is dropped when another is made.
#[derive(Default)]
struct Pictures {
    made: std::collections::HashMap<usize, (std::sync::Weak<BitmapGlyph>, Arc<Image>)>,
}

/// More entries than this, and those whose picture is gone are dropped when another is made.
const SWEEP_AT: usize = 128;

impl Pictures {
    fn image(&mut self, picture: &Arc<BitmapGlyph>) -> Arc<Image> {
        let key = Arc::as_ptr(picture) as usize;

        // The address may be that of a picture that is gone and has another in its place.
        if let Some((held, image)) = self.made.get(&key)
            && held
                .upgrade()
                .is_some_and(|held| Arc::ptr_eq(&held, picture))
        {
            return image.clone();
        }

        if self.made.len() > SWEEP_AT {
            self.made.retain(|_, (held, _)| held.strong_count() > 0);
        }

        let image = Image::new(picture.width, picture.height, picture.rgba.clone());

        self.made
            .insert(key, (Arc::downgrade(picture), image.clone()));

        image
    }
}

/// How many images are kept for pictures that are still there.
#[cfg(test)]
fn pictures_kept() -> usize {
    PICTURES.with(|pictures| {
        let pictures = pictures.borrow();

        pictures
            .made
            .values()
            .filter(|(held, _)| held.strong_count() > 0)
            .count()
    })
}

thread_local! {
    static PICTURES: std::cell::RefCell<Pictures> = std::cell::RefCell::default();
}

/// What draws a glyph that a font has as a picture, with its pen at `at`, at `size` points to the
/// em. The picture is as opaque as the text.
fn picture_command(picture: &Arc<BitmapGlyph>, size: f32, text: Color, at: Point) -> Command {
    let image = PICTURES.with(|pictures| pictures.borrow_mut().image(picture));
    let rect = Rect::new(
        at.x + picture.left * size,
        at.y - (picture.bottom + picture.em_height) * size,
        picture.em_width * size,
        picture.em_height * size,
    );

    Command::Image(ImageCommand {
        rect,
        uv: Rect::new(0.0, 0.0, 1.0, 1.0),
        image,
        opacity: text.a,
    })
}

/// The colour of the font as a colour: the text's where it is the text's, and as opaque as both.
fn resolve(colour: ColourColour, text: Color) -> Color {
    match colour.rgb {
        Some([r, g, b]) => {
            let channel = |value: u8| f32::from(value) / 255.0;

            Color::new(channel(r), channel(g), channel(b), colour.alpha * text.a)
        }
        None => text.with_alpha(text.a * colour.alpha),
    }
}

/// Adds what draws one fill of a colour glyph whose pen is at `at`.
fn add_fill(
    commands: &mut Vec<Command>,
    fonts: &FontLibrary,
    font: FontId,
    fill: &ColourFill,
    (size, text): (f32, Color),
    at: Point,
) {
    match fill {
        ColourFill::Layer { glyph, color } => {
            let layer_color = resolve(*color, text);

            // A layer goes on the run before it when it is the same, and after it otherwise: layers
            // of one colour that are not next to each other are not the same run, since what is
            // between them is drawn over the first.
            let layer_fill = ShapeStyle::Color(layer_color);
            let mut runs: Vec<GlyphRun> = match commands.last() {
                Some(Command::Glyphs(run))
                    if run.font == font
                        && run.fill == layer_fill
                        && run.kind == FieldKind::Single =>
                {
                    match commands.pop() {
                        Some(Command::Glyphs(run)) => vec![run],
                        _ => Vec::new(),
                    }
                }
                _ => Vec::new(),
            };

            add(
                &mut runs,
                fonts,
                (font, *glyph),
                (FieldKind::Single, size, layer_fill),
                at,
                |runs| (!runs.is_empty()).then_some(0),
            );
            commands.extend(runs.into_iter().map(Command::Glyphs));
        }
        ColourFill::Path {
            polygons,
            bounds,
            paint,
        } => {
            let Some(style) = style_of(paint, bounds, size, text) else {
                return;
            };
            commands.push(Command::Path(PathCommand {
                polygons: polygons.clone(),
                bounds: *bounds,
                scale: size,
                offset: at,
                fill: style,
                rule: FillRule::NonZero,
            }));
        }
    }
}

/// What fills a path of a colour glyph, from a paint in ems: the places of a gradient are
/// fractions of the box of the path, and the radii of rings are points. `None` for a gradient of a
/// path that has no extent.
fn style_of(paint: &ColourPaint, bounds: &Rect, size: f32, text: Color) -> Option<ShapeStyle> {
    let stops = |stops: &[ColourStop]| {
        Stops(
            stops
                .iter()
                .map(|stop| GradientStop::new(resolve(stop.color, text), stop.offset))
                .collect(),
        )
    };
    let unit = |(x, y): (f32, f32)| {
        UnitPoint::new(
            (x - bounds.x) / bounds.width,
            (y - bounds.y) / bounds.height,
        )
    };

    match paint {
        ColourPaint::Solid(color) => Some(ShapeStyle::Color(resolve(*color, text))),
        _ if bounds.width <= 0.0 || bounds.height <= 0.0 => None,
        ColourPaint::Linear {
            start,
            end,
            stops: colours,
        } => Some(ShapeStyle::Linear(LinearGradient {
            stops: stops(colours),
            start: unit(*start),
            end: unit(*end),
        })),
        ColourPaint::Radial {
            center,
            start_radius,
            end_radius,
            stops: colours,
        } => Some(ShapeStyle::Radial(RadialGradient {
            stops: stops(colours),
            center: unit(*center),
            start_radius: start_radius * size,
            end_radius: end_radius * size,
        })),
    }
}

/// Representative colour for colour/bitmap glyphs when the text fill is a gradient or backdrop.
fn fallback_color(fill: &ShapeStyle) -> Color {
    match fill {
        ShapeStyle::Color(color) => *color,
        ShapeStyle::Linear(g) => g.stops.0.first().map_or(Color::WHITE, |s| s.color),
        ShapeStyle::Radial(g) => g.stops.0.first().map_or(Color::WHITE, |s| s.color),
        ShapeStyle::Elliptical(g) => g.stops.0.first().map_or(Color::WHITE, |s| s.color),
        ShapeStyle::Angular(g) => g.stops.0.first().map_or(Color::WHITE, |s| s.color),
        ShapeStyle::Backdrop(b) => b.tint,
    }
}

/// Puts the glyph at `at` on the run that `find` picks, or on a new one: nothing for a glyph with no
/// outline.
fn add(
    runs: &mut Vec<GlyphRun>,
    fonts: &FontLibrary,
    (font, glyph): (FontId, u32),
    (kind, size, fill): (FieldKind, f32, ShapeStyle),
    at: Point,
    find: impl FnOnce(&[GlyphRun]) -> Option<usize>,
) {
    let Some((ink_x, ink_y, ink_width, ink_height)) = fonts.ink_bounds(font, glyph, size) else {
        return;
    };

    let ink = Rect::new(at.x + ink_x, at.y + ink_y, ink_width, ink_height);
    let index = match find(runs) {
        Some(index) => index,
        None => {
            runs.push(GlyphRun {
                font,
                kind,
                size,
                fill,
                glyphs: Vec::new(),
                bounds: ink,
                fill_bounds: None,
            });

            runs.len() - 1
        }
    };
    let run = &mut runs[index];

    run.glyphs.push(PlacedGlyph {
        glyph,
        x: at.x,
        y: at.y,
    });
    run.bounds = run.bounds.union(ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use elg_text::{FontDescription, LayoutOptions, Weight};

    /// The runs of glyphs among the commands.
    fn glyph_runs(commands: Vec<Command>) -> Vec<GlyphRun> {
        commands
            .into_iter()
            .filter_map(|command| match command {
                Command::Glyphs(run) => Some(run),
                _ => None,
            })
            .collect()
    }

    const FONT: &[u8] = include_bytes!("../../../elg-text/tests/data/NotoSans-Regular-golden.ttf");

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

    /// The one run of `text` in the font, empty when there is nothing to draw.
    fn run(text: &str, size: f32, origin: Point) -> (GlyphRun, TextLayout) {
        let (library, font) = setup();
        let layout = library
            .layout(text, &LayoutOptions::new(font, size))
            .unwrap();

        let mut runs = glyph_runs(GlyphRun::from_layout(
            &library,
            &layout,
            FieldKind::Multi,
            size,
            Color::WHITE,
            origin,
            layout.width(),
            TextAlignment::Leading,
            1.0,
        ));

        assert!(runs.len() <= 1, "one font, one run");

        let run = runs.pop().unwrap_or(GlyphRun {
            font,
            kind: FieldKind::Multi,
            size,
            fill: ShapeStyle::Color(Color::WHITE),
            glyphs: Vec::new(),
            bounds: Rect::default(),
            fill_bounds: None,
        });

        (run, layout)
    }

    #[test]
    fn spaces_are_left_out_and_every_other_glyph_is_placed_along_the_baseline() {
        let (run, layout) = run("a b", 20.0, Point::new(10.0, 5.0));

        assert_eq!(run.glyphs.len(), 2, "the space has no outline");

        let baseline = layout.baseline(0, 5.0, 1.0);

        assert!(run.glyphs.iter().all(|glyph| glyph.y == baseline));
        assert_eq!(run.glyphs[0].x, 10.0);
        assert!(run.glyphs[1].x > run.glyphs[0].x);
    }

    #[test]
    fn the_bounds_hold_the_ink_even_where_a_glyph_overhangs_its_advance() {
        let size = 96.0;
        let origin = Point::new(20.0, 10.0);

        let (run, layout) = run("jA", size, origin);

        // A j hangs left of its pen position, so the run starts left of the frame's edge.
        assert!(run.bounds.min_x() < origin.x, "{:?}", run.bounds);

        // And the bounds are the union of the glyphs' own boxes: they reach the ink's extremes.
        let (library, font) = setup();

        for glyph in &run.glyphs {
            let (x, y, width, height) = library.ink_bounds(font, glyph.glyph, size).unwrap();
            let ink = Rect::new(glyph.x + x, glyph.y + y, width, height);

            assert_eq!(run.bounds.union(ink), run.bounds);
        }

        assert!(layout.width() > 0.0);
    }

    #[test]
    fn lines_are_aligned_and_an_ellipsis_is_part_of_the_run() {
        let (library, font) = setup();

        let mut options = LayoutOptions::new(font, 20.0);
        options.max_width = Some(60.0);
        options.line_limit = Some(1);

        let layout = library.layout("one two three four five", &options).unwrap();

        let run = glyph_runs(GlyphRun::from_layout(
            &library,
            &layout,
            FieldKind::Multi,
            20.0,
            Color::WHITE,
            Point::new(0.0, 0.0),
            100.0,
            TextAlignment::Trailing,
            1.0,
        ))
        .remove(0);

        let right_edge = run.glyphs.iter().map(|g| g.x).fold(0.0, f32::max);

        assert!(
            right_edge > 100.0 - 40.0,
            "a trailing line sits against the right: {right_edge}"
        );

        let line = &layout.lines()[0];

        assert!(
            run.glyphs.len() >= line.glyphs.len(),
            "the ellipsis glyphs are placed too"
        );
    }

    #[test]
    fn empty_text_has_no_glyphs_and_empty_bounds() {
        let (run, _) = run("", 20.0, Point::new(3.0, 4.0));

        assert!(run.glyphs.is_empty());
        assert_eq!(run.bounds, Rect::default());
    }

    #[test]
    fn a_colour_glyph_is_a_run_for_each_layer_in_its_colour_over_the_plain_glyphs() {
        let mut library = FontLibrary::new();
        let description = |family: &str| FontDescription {
            family: family.into(),
            weight: Weight::REGULAR,
            italic: false,
        };
        let primary = library
            .register(
                &include_bytes!("../../../elg-text/tests/data/Primary.ttf")[..],
                0,
                description("Primary"),
            )
            .unwrap();
        let colour = library
            .register(
                &include_bytes!("../../../elg-text/tests/data/Colour.ttf")[..],
                0,
                description("Colour"),
            )
            .unwrap();

        library.add_emoji_font(colour);

        let text = "a\u{1F600}\u{2764}\u{FE0F}";
        let layout = library
            .layout(text, &LayoutOptions::new(primary, 20.0))
            .unwrap();
        let text_colour = Color::new(0.2, 0.4, 0.6, 0.5);
        let runs = glyph_runs(GlyphRun::from_layout(
            &library,
            &layout,
            FieldKind::Multi,
            20.0,
            text_colour,
            Point::new(0.0, 0.0),
            layout.width(),
            TextAlignment::Leading,
            1.0,
        ));

        // The plain letter first, in the text colour; then the face's two layers and the heart's two.
        assert_eq!(runs.len(), 5);
        assert_eq!((runs[0].font, runs[0].kind), (primary, FieldKind::Multi));
        assert_eq!(runs[0].fill, ShapeStyle::Color(text_colour));

        for run in &runs[1..] {
            assert_eq!((run.font, run.kind), (colour, FieldKind::Single));
            assert_eq!(run.glyphs.len(), 1);
        }

        // The layer colours are their own; the opacity of the text is on them.
        assert_eq!(
            runs[1].fill,
            ShapeStyle::Color(Color::new(1.0, 200.0 / 255.0, 0.0, 0.5))
        );
        assert_eq!(
            runs[2].fill,
            ShapeStyle::Color(Color::new(0.0, 0.0, 0.0, 0.5))
        );
        assert_eq!(
            runs[3].fill,
            ShapeStyle::Color(Color::new(1.0, 0.0, 0.0, 0.5))
        );

        // A layer in the colour of the text takes it.
        assert_eq!(runs[4].fill, ShapeStyle::Color(text_colour));

        // Layers of one glyph are where the glyph is.
        assert_eq!(runs[1].glyphs[0].x, runs[2].glyphs[0].x);
        assert!(runs[3].glyphs[0].x > runs[1].glyphs[0].x);
    }

    #[test]
    fn the_colour_glyphs_of_a_run_take_the_colour_and_the_opacity_of_that_run() {
        let mut library = FontLibrary::new();
        let description = |family: &str| FontDescription {
            family: family.into(),
            weight: Weight::REGULAR,
            italic: false,
        };
        let primary = library
            .register(
                &include_bytes!("../../../elg-text/tests/data/Primary.ttf")[..],
                0,
                description("Primary"),
            )
            .unwrap();
        let colour = library
            .register(
                &include_bytes!("../../../elg-text/tests/data/Colour.ttf")[..],
                0,
                description("Colour"),
            )
            .unwrap();

        library.add_emoji_font(colour);

        // The heart, with its selector, is a run of its own: bytes 5 to 11.
        let text = "a\u{1F600}\u{2764}\u{FE0F}";
        let runs = [elg_text::StyledRun::new(5..11, primary)];
        let layout = library
            .layout_runs(text, &runs, &LayoutOptions::new(primary, 20.0))
            .unwrap();
        let text_colour = Color::new(0.2, 0.4, 0.6, 0.5);
        let of_run = Color::new(0.9, 0.1, 0.3, 1.0);
        let looks = [crate::display::RunLook {
            fill: Some(ShapeStyle::Color(of_run)),
            ..crate::display::RunLook::default()
        }];
        let look = TextLook::with_runs(text_colour, &looks);
        let drawn = glyph_runs(GlyphRun::from_layout_with(
            &library,
            &layout,
            FieldKind::Multi,
            20.0,
            &look,
            Point::new(0.0, 0.0),
            layout.width(),
            TextAlignment::Leading,
            1.0,
        ));

        // The face is outside the run: its layers keep their own colours at the opacity of the
        // text.
        assert_eq!(
            drawn[1].fill,
            ShapeStyle::Color(Color::new(1.0, 200.0 / 255.0, 0.0, 0.5))
        );
        // The heart is in it: its layer in the colour of the text is the colour of the run, and its
        // other layer keeps its own colour at the opacity of the run.
        assert_eq!(
            drawn[3].fill,
            ShapeStyle::Color(Color::new(1.0, 0.0, 0.0, 1.0))
        );
        assert_eq!(drawn[4].fill, ShapeStyle::Color(of_run));
    }

    #[test]
    fn colour_glyphs_with_gradients_and_transforms_are_paths_in_the_order_they_are_drawn() {
        let mut library = FontLibrary::new();
        let font = library
            .register(
                &include_bytes!("../../../elg-text/tests/data/Colour1.ttf")[..],
                0,
                FontDescription {
                    family: "Colour1".into(),
                    weight: Weight::REGULAR,
                    italic: false,
                },
            )
            .unwrap();

        // The alpha, the moved square, the linear gradient and the list of two layers.
        let text = "\u{1F601}\u{1F603}\u{1F604}\u{1F607}";
        let layout = library
            .layout(text, &LayoutOptions::new(font, 100.0))
            .unwrap();
        let text_colour = Color::new(0.0, 1.0, 0.0, 0.5);
        let commands = GlyphRun::from_layout(
            &library,
            &layout,
            FieldKind::Multi,
            100.0,
            text_colour,
            Point::new(10.0, 0.0),
            layout.width(),
            TextAlignment::Leading,
            1.0,
        );

        let kinds: Vec<&str> = commands
            .iter()
            .map(|command| match command {
                Command::Glyphs(run) if run.kind == FieldKind::Single => "layer",
                Command::Glyphs(_) => "plain",
                Command::Path(_) => "path",
                _ => "other",
            })
            .collect();

        // Alpha: a layer. Moved and linear: paths. Then the two layers of the list, each a layer.
        assert_eq!(kinds, ["layer", "path", "path", "layer", "layer"]);

        // The paint's half opacity under the half opacity of the text.
        let Command::Glyphs(alpha) = &commands[0] else {
            panic!("{:?}", commands[0]);
        };
        let ShapeStyle::Color(alpha_color) = alpha.fill else {
            panic!("{:?}", alpha.fill);
        };

        assert!((alpha_color.a - 0.25).abs() < 0.01, "{alpha_color:?}");

        // The moved square is filled with red, at the size of the text, from the pen.
        let Command::Path(moved) = &commands[1] else {
            panic!("{:?}", commands[1]);
        };

        assert_eq!(moved.scale, 100.0);
        assert_eq!(
            moved.fill,
            ShapeStyle::Color(Color::new(1.0, 0.0, 0.0, 0.5))
        );
        assert!(
            (moved.bounds.width - 0.3).abs() < 1e-3,
            "in the units of the path: {:?}",
            moved.bounds
        );

        // The gradient runs along the bottom edge of the box of the square, from its left to its
        // right: (0, 1) to (1, 1) in fractions of the box.
        let Command::Path(linear) = &commands[2] else {
            panic!("{:?}", commands[2]);
        };
        let ShapeStyle::Linear(gradient) = &linear.fill else {
            panic!("{:?}", linear.fill);
        };

        assert_eq!((gradient.start.x, gradient.start.y), (0.0, 1.0));
        assert_eq!((gradient.end.x, gradient.end.y), (1.0, 1.0));
        assert_eq!(gradient.stops.0.len(), 2);
    }

    fn picture_library(bytes: &'static [u8]) -> (FontLibrary, elg_text::FontId) {
        let mut library = FontLibrary::new();
        let font = library
            .register(
                bytes,
                0,
                FontDescription {
                    family: "Pictures".into(),
                    weight: Weight::REGULAR,
                    italic: false,
                },
            )
            .unwrap();

        (library, font)
    }

    fn commands_for(library: &FontLibrary, font: elg_text::FontId, text: &str) -> Vec<Command> {
        let layout = library
            .layout(text, &LayoutOptions::new(font, 20.0))
            .unwrap();

        GlyphRun::from_layout(
            library,
            &layout,
            FieldKind::Multi,
            20.0,
            Color::new(1.0, 1.0, 1.0, 0.5),
            Point::new(10.0, 5.0),
            layout.width(),
            TextAlignment::Leading,
            1.0,
        )
    }

    #[test]
    fn a_glyph_that_is_a_picture_is_an_image_at_the_size_of_the_text_as_opaque_as_it() {
        let (library, font) =
            picture_library(include_bytes!("../../../elg-text/tests/data/Bitmap.ttf"));
        let commands = commands_for(&library, font, "\u{1F600}");
        let [Command::Image(image)] = &commands[..] else {
            panic!("{commands:?}");
        };

        // 1 by a half em of pixels, 16 by 8, at 20 points to the em: 20 by 10. Its lower left
        // corner is 2 sixteenths of an em right of the pen and one up from the baseline, which is the
        // ascent (0.8 em) below the top of the frame.
        let baseline = 5.0 + 0.8 * 20.0;

        assert_eq!((image.rect.width, image.rect.height), (20.0, 10.0));
        assert!(
            (image.rect.x - (10.0 + 2.5)).abs() < 1e-3,
            "{:?}",
            image.rect
        );
        assert!(
            (image.rect.y - (baseline - 1.25 - 10.0)).abs() < 1e-3,
            "{:?}",
            image.rect
        );
        assert_eq!(image.opacity, 0.5);
        assert_eq!((image.image.width, image.image.height), (16, 8));

        // Drawn again, it is the same image, which the renderer already has.
        let again = commands_for(&library, font, "\u{1F600}");
        let [Command::Image(next)] = &again[..] else {
            panic!("{again:?}");
        };

        assert!(Arc::ptr_eq(&image.image, &next.image));
    }

    #[test]
    fn every_picture_of_a_screenful_is_the_same_image_when_drawn_again() {
        let (library, font) =
            picture_library(include_bytes!("../../../elg-text/tests/data/Bitmaps.ttf"));
        let text: String = (0..300)
            .map(|i| char::from_u32(0xE000 + i).unwrap())
            .collect();
        let images = |commands: Vec<Command>| -> Vec<Arc<Image>> {
            commands
                .into_iter()
                .filter_map(|command| match command {
                    Command::Image(image) => Some(image.image),
                    _ => None,
                })
                .collect()
        };
        let first = images(commands_for(&library, font, &text));
        let second = images(commands_for(&library, font, &text));

        // More than the 256 that were once kept: none is made again, and so none is sent to the
        // renderer again.
        assert_eq!(first.len(), 300);
        assert!(first.iter().zip(&second).all(|(a, b)| Arc::ptr_eq(a, b)));
    }

    #[test]
    fn the_image_of_a_picture_that_the_library_let_go_is_not_kept_for_ever() {
        let (library, font) =
            picture_library(include_bytes!("../../../elg-text/tests/data/Bitmaps.ttf"));
        let text: String = (0..300)
            .map(|i| char::from_u32(0xE000 + i).unwrap())
            .collect();

        // Room for 100 of the pictures of 4 by 4 pixels, as the library keeps them.
        library.set_picture_budget(100 * 64);

        let commands = commands_for(&library, font, &text);

        // What was drawn is held by the commands, as it is by a frame; what is not is gone with its
        // picture, which the library has let go.
        drop(commands);

        assert!(pictures_kept() <= 100, "{}", pictures_kept());
    }
}

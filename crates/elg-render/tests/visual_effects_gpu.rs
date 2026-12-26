//! GPU rendering tests for gradient angles, spread modes, perceptual colour-space interpolation,
//! text shadows, and text outlines.

mod common;

use common::*;
use elg_geometry::{CornerRadii, Point, Rect};
use elg_paint::{
    AngularGradient, Color, ColorSpace, EllipticalGradient, LinearGradient, RadialGradient,
    ShapeStyle, SpreadMode, Stops, TextShadow, TextStroke, UnitPoint,
};
use elg_render::display::{Command, GlyphRun, TextLook};
use elg_text::{FieldKind, LayoutOptions, TextAlignment};

#[test]
fn linear_gradient_angle_renders_css_directions() {
    let Some(context) = context() else { return };
    let stops = Stops::evenly(&[Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0)]);

    // 0deg: bottom (red) to top (blue).
    let up = draw(
        &context,
        &scene(
            32,
            32,
            Color::BLACK,
            vec![rect(
                Rect::new(0.0, 0.0, 32.0, 32.0),
                CornerRadii::default(),
                ShapeStyle::Linear(LinearGradient::angle(0.0, stops.clone())),
            )],
        ),
    );
    assert!(up.at(16, 30)[0] > 230 && up.at(16, 30)[2] < 30);
    assert!(up.at(16, 1)[2] > 230 && up.at(16, 1)[0] < 30);

    // 90deg: left (red) to right (blue).
    let right = draw(
        &context,
        &scene(
            32,
            32,
            Color::BLACK,
            vec![rect(
                Rect::new(0.0, 0.0, 32.0, 32.0),
                CornerRadii::default(),
                ShapeStyle::Linear(LinearGradient::angle(90.0, stops.clone())),
            )],
        ),
    );
    assert!(right.at(1, 16)[0] > 230 && right.at(1, 16)[2] < 30);
    assert!(right.at(30, 16)[2] > 230 && right.at(30, 16)[0] < 30);

    // 180deg: top (red) to bottom (blue).
    let down = draw(
        &context,
        &scene(
            32,
            32,
            Color::BLACK,
            vec![rect(
                Rect::new(0.0, 0.0, 32.0, 32.0),
                CornerRadii::default(),
                ShapeStyle::Linear(LinearGradient::angle(180.0, stops.clone())),
            )],
        ),
    );
    assert!(down.at(16, 1)[0] > 230 && down.at(16, 1)[2] < 30);
    assert!(down.at(16, 30)[2] > 230 && down.at(16, 30)[0] < 30);

    // 45deg: bottom-left (red) to top-right (blue).
    let diag = draw(
        &context,
        &scene(
            32,
            32,
            Color::BLACK,
            vec![rect(
                Rect::new(0.0, 0.0, 32.0, 32.0),
                CornerRadii::default(),
                ShapeStyle::Linear(LinearGradient::angle(45.0, stops)),
            )],
        ),
    );
    assert!(diag.at(1, 30)[0] > 220 && diag.at(1, 30)[2] < 40);
    assert!(diag.at(30, 1)[2] > 220 && diag.at(30, 1)[0] < 40);
}

#[test]
fn gradient_spread_modes_repeat_and_reflect_across_all_gradient_kinds() {
    let Some(context) = context() else { return };
    let stops = Stops::evenly(&[Color::BLACK, Color::WHITE]);

    // Linear gradient spanning only the first quarter (0..0.25) across 100 px:
    // x = 5 is t = 0.2 (dark), x = 20 is t = 0.8 (bright),
    // x = 30 is t = 1.2 -> Repeat gives 0.2 (dark), Reflect gives 0.8 (bright).
    let linear_repeat = draw(
        &context,
        &scene(
            100,
            4,
            Color::BLACK,
            vec![rect(
                Rect::new(0.0, 0.0, 100.0, 4.0),
                CornerRadii::default(),
                ShapeStyle::Linear(
                    LinearGradient::new(
                        stops.clone(),
                        UnitPoint::new(0.0, 0.5),
                        UnitPoint::new(0.25, 0.5),
                    )
                    .spread(SpreadMode::Repeat),
                ),
            )],
        ),
    );
    let linear_reflect = draw(
        &context,
        &scene(
            100,
            4,
            Color::BLACK,
            vec![rect(
                Rect::new(0.0, 0.0, 100.0, 4.0),
                CornerRadii::default(),
                ShapeStyle::Linear(
                    LinearGradient::new(
                        stops.clone(),
                        UnitPoint::new(0.0, 0.5),
                        UnitPoint::new(0.25, 0.5),
                    )
                    .spread(SpreadMode::Reflect),
                ),
            )],
        ),
    );
    assert!(
        near(linear_repeat.at(5, 2)[0], linear_repeat.at(30, 2)[0], 6),
        "repeat should wrap at period 25px: {:?} vs {:?}",
        linear_repeat.at(5, 2),
        linear_repeat.at(30, 2)
    );
    assert!(
        linear_reflect.at(30, 2)[0] > 180 && linear_repeat.at(30, 2)[0] < 80,
        "reflect at t=1.2 should mirror to 0.8: reflect={:?} repeat={:?}",
        linear_reflect.at(30, 2),
        linear_repeat.at(30, 2)
    );

    // Radial gradient from 0..16 px with Repeat wraps back to dark just past 16 px.
    let radial = draw(
        &context,
        &scene(
            64,
            64,
            Color::BLACK,
            vec![rect(
                Rect::new(0.0, 0.0, 64.0, 64.0),
                CornerRadii::default(),
                ShapeStyle::Radial(
                    RadialGradient::new(stops.clone(), UnitPoint::CENTER, 0.0, 16.0)
                        .spread(SpreadMode::Repeat),
                ),
            )],
        ),
    );
    assert!(
        radial.at(32 + 14, 32)[0] > 190,
        "near r=16: {:?}",
        radial.at(46, 32)
    );
    assert!(
        radial.at(32 + 18, 32)[0] < 60,
        "wrapped past r=16: {:?}",
        radial.at(50, 32)
    );

    // Elliptical gradient from 0..0.25 with Reflect peaks at 0.25 and returns toward black at 0.5.
    let elliptical = draw(
        &context,
        &scene(
            64,
            64,
            Color::BLACK,
            vec![rect(
                Rect::new(0.0, 0.0, 64.0, 64.0),
                CornerRadii::default(),
                ShapeStyle::Elliptical(
                    EllipticalGradient::new(stops.clone(), UnitPoint::CENTER, 0.0, 0.25)
                        .spread(SpreadMode::Reflect),
                ),
            )],
        ),
    );
    assert!(elliptical.at(32 + 16, 32)[0] > 230);
    assert!(elliptical.at(32 + 30, 32)[0] < 50);

    // Angular gradient spanning 0..90deg with Repeat repeats cleanly in the second quadrant.
    let angular = draw(
        &context,
        &scene(
            64,
            64,
            Color::BLACK,
            vec![rect(
                Rect::new(0.0, 0.0, 64.0, 64.0),
                CornerRadii::default(),
                ShapeStyle::Angular(
                    AngularGradient::new(stops, UnitPoint::CENTER, 0.0, 90.0)
                        .spread(SpreadMode::Repeat),
                ),
            )],
        ),
    );
    // Just past 90deg (pointing slightly left of straight down) wraps near 0 (dark), whereas
    // just before 90deg (pointing slightly right of straight down) is near 1 (bright).
    assert!(
        angular.at(35, 56)[0] > 190,
        "before 90deg: {:?}",
        angular.at(35, 56)
    );
    assert!(
        angular.at(29, 56)[0] < 60,
        "after 90deg wrap: {:?}",
        angular.at(29, 56)
    );
}

#[test]
fn gradient_color_spaces_render_perceptual_oklab_and_oklch_midpoints() {
    let Some(context) = context() else { return };
    let stops = Stops::evenly(&[Color::rgb(0.0, 0.0, 1.0), Color::rgb(1.0, 1.0, 0.0)]);

    let sample = |space: ColorSpace| {
        let gradient = LinearGradient::new(stops.clone(), UnitPoint::LEADING, UnitPoint::TRAILING)
            .color_space(space);
        let frame = draw(
            &context,
            &scene(
                100,
                4,
                Color::BLACK,
                vec![rect(
                    Rect::new(0.0, 0.0, 100.0, 4.0),
                    CornerRadii::default(),
                    ShapeStyle::Linear(gradient),
                )],
            ),
        );
        frame.at(49, 2)
    };

    let srgb = sample(ColorSpace::Srgb);
    let oklab = sample(ColorSpace::Oklab);
    let oklch = sample(ColorSpace::Oklch);

    // sRGB blue->yellow midpoint is muddy gray (~128, 128, 128).
    assert!(
        near(srgb[0], 128, 4) && near(srgb[1], 128, 4) && near(srgb[2], 128, 4),
        "{srgb:?}"
    );
    // Oklab midpoint is noticeably brighter in green than sRGB gray.
    assert!(oklab[1] > srgb[1] + 25, "oklab={oklab:?} srgb={srgb:?}");
    // Oklch sweeps through vivid green-cyan rather than gray.
    assert!(oklch[1] > 180 && oklch[0] < 70, "oklch={oklch:?}");
}

#[test]
fn text_shadow_renders_sharp_and_blurred_shadows_behind_glyphs() {
    let Some(context) = context() else { return };
    let (library, ids) = fonts(1);
    let font = ids[0];
    let size = 48.0;
    let layout = library
        .layout("H", &LayoutOptions::new(font, size))
        .expect("layout");

    let render_with = |shadow: Option<TextShadow>| {
        let look = TextLook::plain(Color::WHITE).with_shadow(shadow);
        let commands = GlyphRun::from_layout_with(
            &library,
            &layout,
            FieldKind::Multi,
            size,
            &look,
            Point::new(12.0, 12.0),
            layout.width(),
            TextAlignment::Leading,
            1.0,
        );
        draw_text(&context, &library, 110, 90, commands)
    };

    let plain = render_with(None);
    let sharp = render_with(Some(TextShadow::new(
        Color::rgb(1.0, 0.0, 0.0),
        0.0,
        24.0,
        0.0,
    )));
    let blurred = render_with(Some(TextShadow::new(
        Color::rgb(1.0, 0.0, 0.0),
        8.0,
        24.0,
        0.0,
    )));

    // Plain white glyph has no pure-red shadow pixels to the right of the glyph.
    let count_red_pixels = |frame: &Frame| -> usize {
        let mut n = 0;
        for y in 0..90 {
            for x in 0..110 {
                let p = frame.at(x, y);
                if p[0] > 40 && p[1] < 20 && p[2] < 20 {
                    n += 1;
                }
            }
        }
        n
    };
    let count_white_pixels = |frame: &Frame| -> usize {
        let mut n = 0;
        for y in 0..90 {
            for x in 0..110 {
                let p = frame.at(x, y);
                if p[0] > 200 && p[1] > 200 && p[2] > 200 {
                    n += 1;
                }
            }
        }
        n
    };

    assert_eq!(count_red_pixels(&plain), 0);
    let sharp_red = count_red_pixels(&sharp);
    let blurred_red = count_red_pixels(&blurred);
    assert!(sharp_red > 50, "sharp text shadow pixels: {sharp_red}");
    assert!(
        blurred_red > sharp_red,
        "blurred shadow should spread wider than sharp shadow: blurred={blurred_red} sharp={sharp_red}"
    );
    // Main white glyph stays intact on top of the shadow.
    assert!(count_white_pixels(&sharp) > 50);
    assert!(count_white_pixels(&blurred) > 50);
}

#[test]
fn text_stroke_renders_outline_around_glyphs_and_supports_hollow_fill() {
    let Some(context) = context() else { return };
    let (library, ids) = fonts(1);
    let font = ids[0];
    let size = 64.0;
    let layout = library
        .layout("O", &LayoutOptions::new(font, size))
        .expect("layout");

    let render_with = |fill: Color, stroke: Option<TextStroke>| {
        let look = TextLook::plain(fill).with_stroke(stroke);
        let commands = GlyphRun::from_layout_with(
            &library,
            &layout,
            FieldKind::Multi,
            size,
            &look,
            Point::new(16.0, 12.0),
            layout.width(),
            TextAlignment::Leading,
            1.0,
        );
        draw_text(&context, &library, 96, 96, commands)
    };

    let plain = render_with(Color::WHITE, None);
    let outlined = render_with(
        Color::WHITE,
        Some(TextStroke::new(Color::rgb(1.0, 0.0, 0.0), 2.5)),
    );
    let hollow = render_with(
        Color::CLEAR,
        Some(TextStroke::new(Color::rgb(0.0, 1.0, 0.0), 2.5)),
    );

    let mut plain_white = 0usize;
    let mut outlined_white = 0usize;
    let mut outlined_red = 0usize;
    let mut hollow_green = 0usize;
    let mut hollow_white = 0usize;

    for y in 0..96 {
        for x in 0..96 {
            let p = plain.at(x, y);
            if p[0] > 200 && p[1] > 200 && p[2] > 200 {
                plain_white += 1;
            }
            let o = outlined.at(x, y);
            if o[0] > 200 && o[1] > 200 && o[2] > 200 {
                outlined_white += 1;
            }
            if o[0] > 120 && o[1] < 40 && o[2] < 40 {
                outlined_red += 1;
            }
            let h = hollow.at(x, y);
            if h[1] > 120 && h[0] < 40 && h[2] < 40 {
                hollow_green += 1;
            }
            if h[0] > 200 && h[1] > 200 && h[2] > 200 {
                hollow_white += 1;
            }
        }
    }

    assert!(plain_white > 100);
    assert!(
        outlined_white >= plain_white / 2,
        "fill must remain visible inside the outline: outlined={outlined_white} plain={plain_white}"
    );
    assert!(
        outlined_red > 50,
        "red outline pixels around glyph: {outlined_red}"
    );
    assert!(hollow_green > 50, "hollow outline pixels: {hollow_green}");
    assert_eq!(
        hollow_white, 0,
        "hollow outline must not fill interior white"
    );

    // Verify a command with no fill and no stroke produces nothing visible.
    let empty_run = Command::Glyphs(GlyphRun {
        font,
        kind: FieldKind::Multi,
        size,
        color: Color::CLEAR,
        glyphs: Vec::new(),
        bounds: Rect::default(),
        shadow: None,
        stroke: None,
    });
    let empty = draw_text(&context, &library, 16, 16, vec![empty_run]);
    assert_eq!(empty.at(8, 8), [0, 0, 0, 255]);
}

//! Text drawn from the glyph atlas.

mod common;

use common::*;
use elg_geometry::Rect;
use elg_paint::{Color, linear_to_srgb};
use elg_text::{FieldKind, GlyphKey};

const SIZE: f32 = 48.0;

/// The sRGB byte that a white glyph of `coverage` leaves over black.
fn over_black(coverage: f32) -> f32 {
    linear_to_srgb(coverage) * 255.0
}

#[test]
fn the_ends_of_a_hyphen_are_drawn_with_the_coverage_of_their_edges() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);

    // A hyphen is a plain rectangle. Its pen starts at x = 10.25, a quarter of a pixel into a pixel,
    // and its baseline is the frame's top plus the font's ascent, snapped to a whole pixel.
    let origin = (10.25, 5.0);
    let ascent = fonts.metrics(ids[0]).unwrap().ascent * SIZE;
    let baseline = (origin.1 + ascent).round();
    let hyphen = text(&fonts, ids[0], "-", SIZE, origin, Color::WHITE);
    let frame = draw_text(&context, &fonts, 80, 80, vec![hyphen]);

    let face = ttf_parser::Face::parse(REGULAR, 0).unwrap();
    let glyph = fonts.shape(ids[0], "-", SIZE).unwrap().glyphs[0].glyph;
    let bbox = face
        .glyph_bounding_box(ttf_parser::GlyphId(glyph as u16))
        .unwrap();
    let scale = SIZE / f32::from(face.units_per_em());

    let left = origin.0 + f32::from(bbox.x_min) * scale;
    let top = baseline - f32::from(bbox.y_max) * scale;
    let bottom = baseline - f32::from(bbox.y_min) * scale;

    // A row through the middle of the bar, and the pixel the left edge falls in.
    let row = ((top + bottom) / 2.0) as usize;
    let edge_pixel = left.floor() as usize;
    let covered = (edge_pixel + 1) as f32 - left;

    let expected = over_black(covered);
    let actual = f32::from(frame.at(edge_pixel, row)[0]);

    assert!(
        (actual - expected).abs() <= 24.0,
        "edge pixel {actual} against {expected}"
    );

    // Just inside the bar is solid, just outside is empty.
    assert_eq!(frame.at(edge_pixel + 3, row)[0], 255);
    assert_eq!(frame.at(edge_pixel - 3, row)[0], 0);

    // Above and below the bar is empty.
    let above = (top.floor() as usize).saturating_sub(3);
    assert_eq!(frame.at(edge_pixel + 6, above)[0], 0);
}

#[test]
fn text_is_drawn_in_its_colour_and_does_not_touch_the_rest() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);

    let red = Color::rgb(1.0, 0.0, 0.0);
    let word = text(&fonts, ids[0], "Hello", 24.0, (4.0, 4.0), red);
    let frame = draw_text(&context, &fonts, 100, 40, vec![word]);

    let mut inked = 0;

    for y in 0..40 {
        for x in 0..100 {
            let [r, g, b, _] = frame.at(x, y);

            // Anything drawn is red over black: no green or blue appears.
            assert_eq!((g, b), (0, 0), "({x}, {y})");

            if r > 128 {
                inked += 1;
            }
        }
    }

    assert!(inked > 60, "the word has ink: {inked} pixels");
    assert_eq!(frame.at(98, 2), [0, 0, 0, 255]);
}

#[test]
fn glyphs_stay_right_when_the_atlas_page_grows_in_the_middle_of_a_frame() {
    let Some(context) = context() else { return };

    // Four fonts' worth of glyphs do not fit the first 512 by 512 page.
    let (fonts, ids) = fonts(5);
    let everything: String = (0x21_u8..0x7F).map(char::from).collect();

    let mut commands = Vec::new();

    for (row, id) in ids.iter().enumerate() {
        // Small enough to see, large enough that every glyph has its own field.
        commands.push(text(
            &fonts,
            *id,
            &everything,
            16.0,
            (2.0, 2.0 + row as f32 * 22.0),
            Color::WHITE,
        ));
    }

    let crowded = draw_text(&context, &fonts, 1500, 130, commands);

    // The same first line drawn alone, with the page never needing to grow.
    let (alone_fonts, alone_ids) = fonts_for_one(&fonts);
    let first = text(
        &alone_fonts,
        alone_ids,
        &everything,
        16.0,
        (2.0, 2.0),
        Color::WHITE,
    );
    let alone = draw_text(&context, &alone_fonts, 1500, 130, vec![first]);

    // The first line's rows must be identical: growing moved nothing.
    for y in 0..20 {
        for x in 0..1500 {
            assert_eq!(crowded.at(x, y), alone.at(x, y), "({x}, {y})");
        }
    }
}

fn fonts_for_one(
    original: &std::sync::Arc<elg_text::FontLibrary>,
) -> (std::sync::Arc<elg_text::FontLibrary>, elg_text::FontId) {
    let _ = original;
    let (library, ids) = fonts(1);

    (library, ids[0])
}

#[test]
fn the_page_grows_past_its_first_size_when_many_glyphs_are_drawn() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(5);
    let everything: String = (0x21_u8..0x7F).map(char::from).collect();

    let commands = ids
        .iter()
        .enumerate()
        .map(|(row, id)| {
            text(
                &fonts,
                *id,
                &everything,
                16.0,
                (2.0, 2.0 + row as f32 * 22.0),
                Color::WHITE,
            )
        })
        .collect();

    let scene = scene(1500, 130, Color::BLACK, commands);
    let target = elg_render::gpu::Target::offscreen(&context, 1500, 130);

    let mut renderer = elg_render::gpu::Renderer::new();
    renderer.set_fonts(fonts);
    renderer.render(&context, &scene, &target);

    let atlas = renderer.atlas().expect("text made an atlas");

    assert!(atlas.side() > 512, "the page grew to {}", atlas.side());
    assert!(atlas.len() > 300);
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn a_renderer_without_fonts_draws_no_text_and_does_not_fail() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);

    let word = text(&fonts, ids[0], "Hello", 24.0, (4.0, 30.0), Color::WHITE);
    let scene = scene(100, 40, Color::BLACK, vec![word]);
    let target = elg_render::gpu::Target::offscreen(&context, 100, 40);

    // No set_fonts call.
    let report = elg_render::gpu::Renderer::new().render(&context, &scene, &target);
    let frame = Frame {
        pixels: target.read_pixels(&context),
        width: 100,
    };

    assert_eq!(report.unsupported, 0);
    assert!(frame.pixels.chunks(4).all(|p| p[0] == 0));
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn glyphs_with_no_outline_and_unknown_fields_draw_nothing() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);

    let spaces = text(&fonts, ids[0], "   ", 24.0, (4.0, 30.0), Color::WHITE);
    let frame = draw_text(&context, &fonts, 100, 40, vec![spaces]);

    assert!(frame.pixels.chunks(4).all(|p| p[0] == 0));

    // Nothing is placed for a key the page never saw.
    let renderer = elg_render::gpu::Renderer::new();
    let key = GlyphKey {
        font: ids[0],
        glyph: 5,
        kind: FieldKind::Multi,
    };

    assert!(
        renderer
            .atlas()
            .and_then(|atlas| atlas.placement(&key))
            .is_none()
    );
    let _ = Rect::new(0.0, 0.0, 1.0, 1.0);
}

#[test]
fn a_scene_bigger_than_the_page_draws_the_same_glyphs_every_frame_without_making_them_again() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);

    // A page that holds only a few of the sixteen glyphs the scene needs.
    let mut renderer = elg_render::gpu::Renderer::new();
    renderer.set_fonts(fonts.clone());
    renderer.set_glyph_page_limits(128, 128);

    let word = text(
        &fonts,
        ids[0],
        "ABCDEFGHIJKLMNOP",
        20.0,
        (2.0, 2.0),
        Color::WHITE,
    );
    let scene = scene(400, 40, Color::BLACK, vec![word]);

    let mut frames = Vec::new();
    let mut made = Vec::new();

    for _ in 0..3 {
        let target = elg_render::gpu::Target::offscreen(&context, 400, 40);

        renderer.render(&context, &scene, &target);

        frames.push(target.read_pixels(&context));
        made.push(renderer.atlas().unwrap().made_and_loaded().0);
    }

    let ink = |pixels: &[u8]| pixels.chunks(4).filter(|p| p[0] > 128).count();

    assert!(ink(&frames[0]) > 100, "some of the text is drawn");
    assert_eq!(frames[0], frames[1], "the same glyphs the next frame");
    assert_eq!(frames[1], frames[2]);
    assert_eq!(made[0], made[2], "and nothing is made again: {made:?}");

    let atlas = renderer.atlas().unwrap();

    assert_eq!(atlas.side(), 128);
    assert!(atlas.len() < 16, "not all of them fit: {}", atlas.len());
}

#[test]
fn a_full_page_starts_over_for_a_scene_with_other_glyphs_and_draws_them() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);

    let mut renderer = elg_render::gpu::Renderer::new();
    renderer.set_fonts(fonts.clone());
    renderer.set_glyph_page_limits(128, 128);

    let draw = |renderer: &mut elg_render::gpu::Renderer, words: &str| {
        let word = text(&fonts, ids[0], words, 20.0, (2.0, 2.0), Color::WHITE);
        let scene = scene(400, 40, Color::BLACK, vec![word]);
        let target = elg_render::gpu::Target::offscreen(&context, 400, 40);

        renderer.render(&context, &scene, &target);

        target.read_pixels(&context)
    };

    let ink = |pixels: &[u8]| pixels.chunks(4).filter(|p| p[0] > 128).count();

    let first = draw(&mut renderer, "ABCDEFGHIJKLMNOP");
    let other = draw(&mut renderer, "QRSTUVWXYZ");

    assert!(ink(&first) > 100);
    assert!(
        ink(&other) > 100,
        "the new letters are drawn after the page started over"
    );

    // A page that was started over must show the glyph as it is, with no leftovers of other glyphs
    // at its edges: the same letters drawn on a fresh page look the same.
    let mut fresh = elg_render::gpu::Renderer::new();
    fresh.set_fonts(fonts.clone());
    fresh.set_glyph_page_limits(128, 128);

    assert_eq!(draw(&mut fresh, "QRSTUVWXYZ"), other);

    // Which glyphs fit must not depend on which worker finished first.
    for _ in 0..8 {
        let mut again = elg_render::gpu::Renderer::new();
        again.set_fonts(fonts.clone());
        again.set_glyph_page_limits(128, 128);

        assert_eq!(draw(&mut again, "ABCDEFGHIJKLMNOP"), first);
    }
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn a_glyph_that_found_the_page_full_is_drawn_once_the_scene_asks_for_it_alone() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);

    let draw = |renderer: &mut elg_render::gpu::Renderer, words: &str| {
        let word = text(&fonts, ids[0], words, 20.0, (2.0, 2.0), Color::WHITE);
        let scene = scene(400, 40, Color::BLACK, vec![word]);
        let target = elg_render::gpu::Target::offscreen(&context, 400, 40);

        renderer.render(&context, &scene, &target);

        target.read_pixels(&context)
    };

    let new_renderer = || {
        let mut renderer = elg_render::gpu::Renderer::new();

        renderer.set_fonts(fonts.clone());
        renderer.set_glyph_page_limits(128, 128);

        renderer
    };

    // The last letters of this line do not fit the page.
    let mut renderer = new_renderer();
    draw(&mut renderer, "ABCDEFGHIJKLMNOP");

    // Asked for on their own, they get the page and are drawn.
    let alone = draw(&mut renderer, "OP");
    let expected = draw(&mut new_renderer(), "OP");

    assert!(alone.chunks(4).filter(|p| p[0] > 128).count() > 20);
    assert_eq!(alone, expected);
}

#[test]
fn a_page_that_grows_to_its_largest_size_and_fills_up_draws_without_errors() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(3);

    let everything: String = (0x21_u8..0x7F).map(char::from).collect();

    let commands = ids
        .iter()
        .enumerate()
        .map(|(row, id)| {
            text(
                &fonts,
                *id,
                &everything,
                16.0,
                (2.0, 2.0 + row as f32 * 22.0),
                Color::WHITE,
            )
        })
        .collect();

    let scene = scene(1500, 70, Color::BLACK, commands);

    // It starts small and may only reach 256, which three fonts' glyphs cannot fit.
    let mut renderer = elg_render::gpu::Renderer::new();
    renderer.set_fonts(fonts);
    renderer.set_glyph_page_limits(128, 256);

    for _ in 0..3 {
        let target = elg_render::gpu::Target::offscreen(&context, 1500, 70);

        renderer.render(&context, &scene, &target);
        target.read_pixels(&context);
    }

    assert_eq!(renderer.atlas().unwrap().side(), 256);
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn a_colour_glyph_is_drawn_in_the_colours_of_its_layers() {
    let Some(context) = context() else { return };
    let mut library = elg_text::FontLibrary::new();
    let colour = library
        .register(
            &include_bytes!("../../elg-text/tests/data/Colour.ttf")[..],
            0,
            elg_text::FontDescription {
                family: "Colour".into(),
                weight: elg_text::Weight::REGULAR,
                italic: false,
            },
        )
        .unwrap();
    let fonts = std::sync::Arc::new(library);

    // The face is a yellow square with a smaller black one in front, from the pen at x = 10 and on a
    // baseline 40 below the top; the heart is a red square with the text colour, blue, in front.
    let layout = fonts
        .layout(
            "\u{1F600}\u{2764}",
            &elg_text::LayoutOptions::new(colour, 100.0),
        )
        .unwrap();
    let commands = elg_render::display::GlyphRun::from_layout(
        &fonts,
        &layout,
        FieldKind::Multi,
        100.0,
        Color::new(0.0, 0.0, 1.0, 1.0),
        elg_geometry::Point::new(10.0, 0.0),
        layout.width(),
        elg_text::TextAlignment::Leading,
        1.0,
    );

    assert_eq!(commands.len(), 4);

    let frame = draw_text(&context, &fonts, 200, 120, commands);

    let baseline = (fonts.metrics(colour).unwrap().ascent * 100.0).round() as usize;
    let at = |x: f32, y: f32| frame.at(x as usize, baseline - (y as usize));

    // Squares of 300 units start 100 units from the pen: 10 points in, and are 30 points wide; the
    // ones in front are 15 wide. `face` is a distance from the pen of the face.
    let face = |x: f32| 10.0 + x;
    let yellow = at(face(35.0), 25.0);
    let black = at(face(17.0), 7.0);

    assert!(
        yellow[0] > 200 && yellow[1] > 120 && yellow[2] < 60,
        "{yellow:?}"
    );
    assert!(black[0] < 60 && black[1] < 60 && black[2] < 60, "{black:?}");

    // The heart is the next glyph, 60 points on: red, and blue where the layer of the text is.
    let red = at(face(60.0 + 35.0), 25.0);
    let blue = at(face(60.0 + 17.0), 7.0);

    assert!(red[0] > 200 && red[1] < 60 && red[2] < 60, "{red:?}");
    assert!(blue[2] > 200 && blue[0] < 60, "{blue:?}");
}

#[test]
fn colour_glyphs_with_gradients_and_a_moved_fill_are_drawn_as_paths_with_their_paints() {
    let Some(context) = context() else { return };
    let mut library = elg_text::FontLibrary::new();
    let font = library
        .register(
            &include_bytes!("../../elg-text/tests/data/Colour1.ttf")[..],
            0,
            elg_text::FontDescription {
                family: "Colour1".into(),
                weight: elg_text::Weight::REGULAR,
                italic: false,
            },
        )
        .unwrap();
    let fonts = std::sync::Arc::new(library);

    // The moved red square, and the square with a gradient from red to blue across it, the second
    // 60 points on from the first, at 100 points to the em from a pen at x = 10.
    let layout = fonts
        .layout(
            "\u{1F603}\u{1F604}",
            &elg_text::LayoutOptions::new(font, 100.0),
        )
        .unwrap();
    let commands = elg_render::display::GlyphRun::from_layout(
        &fonts,
        &layout,
        FieldKind::Multi,
        100.0,
        Color::WHITE,
        elg_geometry::Point::new(10.0, 0.0),
        layout.width(),
        elg_text::TextAlignment::Leading,
        1.0,
    );

    assert_eq!(commands.len(), 2);

    let frame = draw_text(&context, &fonts, 200, 120, commands);
    let baseline = (fonts.metrics(font).unwrap().ascent * 100.0).round() as usize;
    let at = |x: f32, y: f32| frame.at(x as usize, baseline - (y as usize));

    // The moved square is 100 units, 10 points, up and to the right of the plain one: its left edge
    // is 20 points from the pen and its bottom 10 up. It is red there and clear below its bottom.
    let red = at(10.0 + 25.0, 20.0);
    let below = at(10.0 + 25.0, 5.0);

    assert!(red[0] > 200 && red[1] < 60 && red[2] < 60, "{red:?}");
    assert!(below[0] < 20 && below[2] < 20, "{below:?}");

    // The gradient square is 10 to 40 points from its pen at 60: red at its left, blue at its right.
    let left = at(10.0 + 60.0 + 12.0, 15.0);
    let right = at(10.0 + 60.0 + 38.0, 15.0);

    assert!(left[0] > 180 && left[2] < 90, "{left:?}");
    assert!(right[2] > 180 && right[0] < 90, "{right:?}");
}

#[test]
fn an_emoji_of_the_noto_color_emoji_of_the_system_is_drawn_in_colour() {
    let Some(context) = context() else { return };
    let path = std::path::Path::new("/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf");

    if !path.is_file() {
        return;
    }

    let mut library = elg_text::FontLibrary::new();
    let font = library.register_file(
        path,
        0,
        elg_text::FontDescription {
            family: "Emoji".into(),
            weight: elg_text::Weight::REGULAR,
            italic: false,
        },
    );
    let fonts = std::sync::Arc::new(library);
    let layout = fonts
        .layout("\u{1F600}", &elg_text::LayoutOptions::new(font, 80.0))
        .unwrap();
    let commands = elg_render::display::GlyphRun::from_layout(
        &fonts,
        &layout,
        FieldKind::Multi,
        80.0,
        Color::WHITE,
        elg_geometry::Point::new(10.0, 10.0),
        layout.width(),
        elg_text::TextAlignment::Leading,
        1.0,
    );

    assert_eq!(commands.len(), 1, "{commands:?}");

    let frame = draw_text(&context, &fonts, 120, 120, commands);
    let yellow = (0..120)
        .flat_map(|y| (0..120).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let [r, g, b, _] = frame.at(x, y);

            r > 200 && g > 140 && b < 110
        })
        .count();

    // The face is a yellow disc of about two thirds of the em across: well over 1,000 pixels.
    assert!(yellow > 1000, "{yellow} yellow pixels");
}

#[test]
fn gradient_text_renders_linear_radial_and_angular_fills_across_glyphs() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);
    let red = Color::rgb(1.0, 0.0, 0.0);
    let blue = Color::rgb(0.0, 0.0, 1.0);
    let green = Color::rgb(0.0, 1.0, 0.0);

    for scale in [1.0_f32, 2.0_f32] {
        let layout = fonts
            .layout("HHHHH", &elg_text::LayoutOptions::new(ids[0], 36.0))
            .unwrap();
        let linear = elg_paint::LinearGradient::colors([red, blue]).from_to(
            elg_paint::UnitPoint::LEADING,
            elg_paint::UnitPoint::TRAILING,
        );
        let commands = elg_render::display::GlyphRun::from_layout(
            &fonts,
            &layout,
            FieldKind::Multi,
            36.0,
            linear,
            elg_geometry::Point::new(8.0, 8.0),
            layout.width(),
            elg_text::TextAlignment::Leading,
            scale,
        );

        let w = (180.0 * scale) as u32;
        let h = (64.0 * scale) as u32;
        let scene = elg_render::display::Scene {
            size: elg_geometry::Size::new(180.0, 64.0),
            scale,
            background: Color::BLACK,
            commands,
        };
        let target = elg_render::gpu::Target::offscreen(&context, w, h);
        let mut renderer = elg_render::gpu::Renderer::new();
        renderer.set_fonts(fonts.clone());
        renderer.render(&context, &scene, &target);
        let frame = Frame {
            pixels: target.read_pixels(&context),
            width: w as usize,
        };

        let mut red_dominant = 0_usize;
        let mut blue_dominant = 0_usize;
        let mut mixed_middle = 0_usize;
        let mut min_red_x = usize::MAX;
        let mut max_blue_x = 0_usize;

        for y in 0..h as usize {
            for x in 0..w as usize {
                let [r, _, b, _] = frame.at(x, y);
                if r > 150 && b < 80 {
                    red_dominant += 1;
                    min_red_x = min_red_x.min(x);
                } else if b > 150 && r < 80 {
                    blue_dominant += 1;
                    max_blue_x = max_blue_x.max(x);
                } else if r > 60 && b > 60 {
                    mixed_middle += 1;
                }
            }
        }

        assert!(
            red_dominant > 40,
            "scale {scale}: expected red-dominant left glyphs ({red_dominant})"
        );
        assert!(
            blue_dominant > 40,
            "scale {scale}: expected blue-dominant right glyphs ({blue_dominant})"
        );
        assert!(
            mixed_middle > 20,
            "scale {scale}: expected blended middle glyphs ({mixed_middle})"
        );
        assert!(
            min_red_x < max_blue_x,
            "scale {scale}: red ({min_red_x}) should appear left of blue ({max_blue_x})"
        );
    }

    // Radial and angular gradients also render visible varied colours on glyphs.
    for style in [
        elg_paint::ShapeStyle::Radial(elg_paint::RadialGradient::new(
            elg_paint::Stops::evenly(&[red, green, blue]),
            elg_paint::UnitPoint::CENTER,
            0.0,
            60.0,
        )),
        elg_paint::ShapeStyle::Angular(elg_paint::AngularGradient::colors([red, green, blue])),
    ] {
        let layout = fonts
            .layout("MMMM", &elg_text::LayoutOptions::new(ids[0], 36.0))
            .unwrap();
        let commands = elg_render::display::GlyphRun::from_layout(
            &fonts,
            &layout,
            FieldKind::Multi,
            36.0,
            style,
            elg_geometry::Point::new(8.0, 8.0),
            layout.width(),
            elg_text::TextAlignment::Leading,
            1.0,
        );
        let frame = draw_text(&context, &fonts, 180, 64, commands);
        let inked = (0..64)
            .flat_map(|y| (0..180).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let [r, g, b, _] = frame.at(x, y);
                r > 80 || g > 80 || b > 80
            })
            .count();
        assert!(
            inked > 200,
            "gradient text should produce inked pixels: {inked}"
        );
    }
}

#[test]
fn hairline_border_renders_exactly_one_physical_pixel_at_multiple_scales() {
    let Some(context) = context() else { return };

    for scale in [1.0_f32, 1.5, 2.0, 3.0] {
        let logical = 40.0;
        let pixels = (logical * scale).round() as u32;
        let hairline = elg_geometry::BorderWidth::Hairline.resolve(scale);
        let cmd = elg_render::display::Command::Rect(elg_render::display::RectCommand {
            rect: Rect::new(4.0, 4.0, 32.0, 32.0),
            radii: elg_geometry::CornerRadii::default(),
            fill: elg_paint::ShapeStyle::Color(Color::CLEAR),
            border: Color::WHITE,
            border_width: hairline,
        });
        let scene = elg_render::display::Scene {
            size: elg_geometry::Size::new(logical, logical),
            scale,
            background: Color::BLACK,
            commands: vec![cmd],
        };
        let target = elg_render::gpu::Target::offscreen(&context, pixels, pixels);
        let mut renderer = elg_render::gpu::Renderer::new();
        renderer.render(&context, &scene, &target);
        let frame = Frame {
            pixels: target.read_pixels(&context),
            width: pixels as usize,
        };

        // Scan a vertical slice through the middle of the top border: exactly 1 bright pixel row.
        let mid_x = (pixels / 2) as usize;
        let top_lit: Vec<usize> = (0..(pixels / 2) as usize)
            .filter(|&y| frame.at(mid_x, y)[0] > 200)
            .collect();
        assert_eq!(
            top_lit.len(),
            1,
            "scale {scale}: top hairline must be 1 physical pixel thick, got rows {top_lit:?}"
        );

        // Scan a horizontal slice through the middle of the left border: exactly 1 bright pixel col.
        let mid_y = (pixels / 2) as usize;
        let left_lit: Vec<usize> = (0..(pixels / 2) as usize)
            .filter(|&x| frame.at(x, mid_y)[0] > 200)
            .collect();
        assert_eq!(
            left_lit.len(),
            1,
            "scale {scale}: left hairline must be 1 physical pixel thick, got cols {left_lit:?}"
        );
    }
}

#[test]
fn continuous_squircle_corners_render_distinctly_from_circular_corners() {
    let Some(context) = context() else { return };

    let render_style = |style: elg_geometry::CornerStyle| -> Frame {
        let mut path = elg_geometry::Path::new();
        path.add_rounded_rect_radii(
            Rect::new(4.0, 4.0, 92.0, 92.0),
            elg_geometry::CornerRadii::all(24.0),
            style,
        );
        let polygons = std::sync::Arc::new(path.flatten(0.1));
        let bounds = path.bounds();
        let cmd = elg_render::display::Command::Path(elg_render::display::PathCommand {
            polygons,
            bounds,
            scale: 1.0,
            offset: elg_geometry::Point::default(),
            fill: elg_paint::ShapeStyle::Color(Color::WHITE),
            rule: elg_geometry::FillRule::NonZero,
        });
        let scene = scene(100, 100, Color::BLACK, vec![cmd]);
        let target = elg_render::gpu::Target::offscreen(&context, 100, 100);
        let mut renderer = elg_render::gpu::Renderer::new();
        renderer.render(&context, &scene, &target);
        Frame {
            pixels: target.read_pixels(&context),
            width: 100,
        }
    };

    let circular = render_style(elg_geometry::CornerStyle::Circular);
    let continuous = render_style(elg_geometry::CornerStyle::Continuous);

    // Center is solid white in both, outer corner is black in both.
    assert_eq!(circular.at(50, 50)[0], 255);
    assert_eq!(continuous.at(50, 50)[0], 255);
    assert_eq!(circular.at(1, 1)[0], 0);
    assert_eq!(continuous.at(1, 1)[0], 0);

    // Corner shoulder pixels differ visibly between continuous squircle and circular arc.
    let mut diff_pixels = 0_usize;
    for y in 0..100 {
        for x in 0..100 {
            if circular.at(x, y)[0].abs_diff(continuous.at(x, y)[0]) > 20 {
                diff_pixels += 1;
            }
        }
    }
    assert!(
        diff_pixels >= 16,
        "continuous corners should differ from circular corners at shoulders ({diff_pixels} pixels)"
    );
}

//! A frame drawn only where it changed equals the same frame drawn whole, within 1 of 255.
//!
//! The scene is ported from the C++ partial-drawing test: it exercises gradients, anti-aliased
//! edges that cross pixels, a layer with a shadow, a rounded clip with a list inside, a box shadow
//! whose blur changes, a backdrop panel over a moving bar, a turning blurred layer with a blend
//! mode, a scroll view, and a path that moves by half a pixel.

mod common;

use common::*;
use elg_geometry::{CornerRadii, FillRule, Point, Rect, Size};
use elg_paint::{
    BackdropFill, BlendMode, Color, LayerTransform, LinearGradient, Shadow, ShapeStyle, Stops,
    UnitPoint,
};
use elg_render::display::{BoxShadowCommand, Clip, Command, Layer, Scene, Scroll};
use elg_render::gpu::{FrameOutcome, FrameRenderer, GpuContext};
use std::sync::Arc;

const WIDTH: f32 = 200.0;
const HEIGHT: f32 = 160.0;

fn fill(r: f32, g: f32, b: f32) -> Color {
    Color::new(r, g, b, 1.0)
}

fn layer(
    bounds: Rect,
    shadow: Option<Shadow>,
    blur: f32,
    blend: BlendMode,
    transform: Option<LayerTransform>,
    children: Vec<Command>,
) -> Command {
    Command::Layer(Box::new(Layer {
        bounds,
        opacity: 1.0,
        shadow,
        inner_shadow: None,
        blur,
        blur_opaque: false,
        color_matrix: None,
        blend,
        transform,
        mask: None,
        children,
    }))
}

fn scene_at(step: i32, scale: f32) -> Scene {
    let s = step as f32;
    let mut c: Vec<Command> = Vec::new();
    let gradient = ShapeStyle::Linear(LinearGradient {
        stops: Stops::evenly(&[fill(0.2, 0.4, 1.0), fill(0.1, 0.8, 0.5)]),
        start: UnitPoint::LEADING,
        end: UnitPoint::TRAILING,
    });
    c.push(rect(
        Rect::new(0.0, 0.0, WIDTH, 50.0),
        CornerRadii::default(),
        gradient,
    ));
    c.push(rect(
        Rect::new(8.0 + 1.5 * s, 8.0, 34.0, 22.0),
        CornerRadii::all(7.0),
        fill(1.0, 0.2, 0.1),
    ));
    let card = Rect::new(120.0, 18.0 + 2.0 * s, 50.0, 36.0);
    let shadow = Shadow {
        color: Color::new(0.0, 0.0, 0.0, 0.5),
        radius: 10.0,
        x: 0.0,
        y: 4.0,
        spread: 0.0,
    };
    c.push(layer(
        card,
        Some(shadow),
        0.0,
        BlendMode::Normal,
        None,
        vec![rect(card, CornerRadii::all(6.0), fill(0.95, 0.95, 1.0))],
    ));
    let items = (0..6)
        .filter(|&i| !(i == 2 && step % 3 == 1))
        .map(|i| {
            let shade = if i % 2 == 0 { 0.3 } else { 0.7 };
            rect(
                Rect::new(8.0, 64.0 + i as f32 * 18.0 - 5.0 * s, 80.0, 16.0),
                CornerRadii::default(),
                fill(shade, shade, 0.9),
            )
        })
        .collect();
    c.push(Command::Clip(Clip {
        rect: Rect::new(8.0, 64.0, 80.0, 70.0),
        radii: CornerRadii::all(10.0),
        children: items,
    }));
    c.push(Command::BoxShadow(BoxShadowCommand {
        rect: Rect::new(104.0, 76.0, 36.0, 26.0),
        radii: CornerRadii::all(4.0),
        color: Color::BLACK,
        radius: if step % 2 == 0 { 4.0 } else { 12.0 },
    }));
    c.push(rect(
        Rect::new(150.0 + 3.0 * s, 96.0, 14.0, 50.0),
        CornerRadii::default(),
        fill(0.6, 0.1, 0.8),
    ));
    c.push(rect(
        Rect::new(146.0, 108.0, 48.0, 30.0),
        CornerRadii::all(5.0),
        ShapeStyle::Backdrop(BackdropFill {
            blur: 6.0,
            brightness: 0.1,
            ..Default::default()
        }),
    ));
    let angle = 0.2 * s;
    let turn = LayerTransform {
        a: angle.cos(),
        b: angle.sin(),
        c: -angle.sin(),
        d: angle.cos(),
        pivot: Point::new(115.0, 130.0),
    };
    c.push(layer(
        Rect::new(100.0, 120.0, 30.0, 20.0),
        None,
        2.0,
        BlendMode::Multiply,
        Some(turn),
        vec![rect(
            Rect::new(100.0, 120.0, 30.0, 20.0),
            CornerRadii::default(),
            fill(1.0, 0.8, 0.0),
        )],
    ));
    let rows = (0..10)
        .map(|row| {
            let shade = if row % 2 == 0 { 0.9 } else { 0.5 };
            let color = if row == 4 && step % 2 == 1 {
                fill(1.0, 0.5, 0.0)
            } else {
                fill(shade, 0.8, shade)
            };
            rect(
                Rect::new(150.0, 2.0 + 12.0 * row as f32, 46.0, 12.0),
                CornerRadii::all(3.0),
                color,
            )
        })
        .collect();
    c.push(Command::Scroll(Scroll {
        id: 7,
        viewport: Rect::new(150.0, 2.0, 46.0, 44.0),
        offset: Point::new(0.0, 3.0 * s),
        children: rows,
    }));
    let triangle = [(0.0, 20.0), (10.0, 0.0), (20.0, 20.0)];
    c.push(path(
        &[&triangle],
        Rect::new(0.0, 0.0, 20.0, 20.0),
        Point::new(60.0, 136.0 - 0.5 * s),
        fill(0.0, 0.5, 0.0),
        FillRule::NonZero,
    ));
    Scene {
        size: Size::new(WIDTH, HEIGHT),
        scale,
        background: Color::WHITE,
        commands: c,
    }
}

fn largest_difference(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

/// The bounding box, in pixels, of where two images differ by more than 1.
fn where_differs(a: &[u8], b: &[u8], scale: f32) -> String {
    let width = (WIDTH * scale).ceil() as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (i, (p, q)) in a.chunks(4).zip(b.chunks(4)).enumerate() {
        if p.iter().zip(q).any(|(x, y)| x.abs_diff(*y) > 1) {
            let (x, y) = (i % width, i / width);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    format!("x {x0}..={x1}, y {y0}..={y1}")
}

fn pixels(context: &GpuContext, renderer: &FrameRenderer) -> Vec<u8> {
    renderer
        .image()
        .expect("a frame was drawn")
        .read_pixels(context)
}

#[test]
fn frames_drawn_only_where_they_changed_match_them_drawn_whole() {
    let Some(context) = context() else { return };
    for scale in [1.0_f32, 1.5] {
        let mut partial = FrameRenderer::new();
        let mut whole = FrameRenderer::new();
        whole.set_full_redraw(true);
        for step in 0..6 {
            let scene = scene_at(step, scale);
            partial.render(&context, &scene);
            whole.render(&context, &scene);
            let difference =
                largest_difference(&pixels(&context, &partial), &pixels(&context, &whole));
            assert!(
                difference <= 1,
                "scale {scale}, step {step}: off by {difference}; differs in {}",
                where_differs(
                    &pixels(&context, &partial),
                    &pixels(&context, &whole),
                    scale
                )
            );
        }
        assert_eq!(partial.frames_drawn(), 6);
        assert_eq!(
            context.errors().count(),
            0,
            "{:?}",
            context.errors().first()
        );
    }
}

#[test]
fn the_renderer_keeps_the_scene_it_was_given_and_not_a_copy_of_it() {
    let Some(context) = context() else { return };
    let mut renderer = FrameRenderer::new();
    let scene = Arc::new(scene_at(0, 1.0));
    let pixels = (WIDTH as u32, HEIGHT as u32);

    renderer.render_sized(&context, &scene, pixels);

    // The one it compares the next frame with is this one, shared: a copy of every command of every frame
    // is work that nothing needs.
    assert_eq!(Arc::strong_count(&scene), 2, "the renderer holds the scene");

    // The next frame replaces it, and the first is let go of.
    let next = Arc::new(scene_at(1, 1.0));

    renderer.render_sized(&context, &next, pixels);

    assert_eq!(Arc::strong_count(&scene), 1, "the first scene is let go of");
    assert_eq!(Arc::strong_count(&next), 2);
}

#[test]
fn a_frame_in_which_nothing_changed_is_neither_drawn_nor_presented() {
    let Some(context) = context() else { return };
    let mut frames = FrameRenderer::new();
    let first = scene_at(0, 1.0);
    assert!(matches!(
        frames.render(&context, &first),
        FrameOutcome::Drawn(_)
    ));
    let before = pixels(&context, &frames);
    assert_eq!(frames.render(&context, &first), FrameOutcome::NoDamage);
    assert_eq!(frames.frames_drawn(), 1);
    assert_eq!(pixels(&context, &frames), before);
    // A command wholly outside the window changes no pixel.
    let mut outside = first.clone();
    outside.commands.push(rect(
        Rect::new(300.0, 20.0, 10.0, 10.0),
        CornerRadii::default(),
        Color::BLACK,
    ));
    assert_eq!(frames.render(&context, &outside), FrameOutcome::NoDamage);
    assert_eq!(frames.frames_drawn(), 1);
    // A visible one does, and only its own area is drawn.
    let mut visible = first.clone();
    visible.commands.push(rect(
        Rect::new(20.0, 140.0, 10.0, 10.0),
        CornerRadii::default(),
        Color::rgb(1.0, 0.0, 0.0),
    ));
    let FrameOutcome::Drawn(damage) = frames.render(&context, &visible) else {
        panic!("expected a drawn frame")
    };
    assert!(damage.area() < 20 * 20, "{damage:?}");
    assert_eq!(frames.frames_drawn(), 2);
}

#[test]
fn a_new_size_or_an_invalidated_renderer_draws_the_whole_window() {
    let Some(context) = context() else { return };
    let mut frames = FrameRenderer::new();
    let scene = scene_at(0, 1.0);
    frames.render(&context, &scene);
    let FrameOutcome::Drawn(whole) = (frames.invalidate(), frames.render(&context, &scene)).1
    else {
        panic!()
    };
    assert_eq!(whole.area(), 200 * 160);
    let bigger = Scene {
        size: Size::new(210.0, 160.0),
        ..scene
    };
    let FrameOutcome::Drawn(whole) = frames.render(&context, &bigger) else {
        panic!()
    };
    assert_eq!(whole.area(), 210 * 160);
}

#[test]
fn masks_and_textures_unused_for_too_long_are_released() {
    let Some(context) = context() else { return };
    let mut frames = FrameRenderer::new();
    // A new frame every second: the triangle moves each frame, so each frame makes a new mask,
    // and one that no frame has used for 5 seconds must not be kept.
    for step in 0..200 {
        elg_core::set_time_override(Some(f64::from(step)));
        let mut scene = scene_at(step, 1.0);
        let picture = elg_render::display::Image::new(2, 2, vec![255; 16]);
        scene
            .commands
            .push(Command::Image(elg_render::display::ImageCommand {
                rect: Rect::new(0.0, 100.0, 2.0, 2.0),
                uv: Rect::new(0.0, 0.0, 1.0, 1.0),
                image: picture,
                opacity: 1.0,
                interpolation: elg_render::display::ImageInterpolation::Linear,
                tint: None,
            }));
        frames.render(&context, &scene);
    }
    let renderer = frames.renderer();
    assert!(
        renderer.masks().len() <= 8,
        "{} masks after 200 seconds of frames",
        renderer.masks().len()
    );
    // Images unused for 10 seconds are released; each frame made a new one.
    assert!(
        renderer.textures().len() <= 13,
        "{} image textures",
        renderer.textures().len()
    );
    elg_core::set_time_override(None);
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn a_path_that_does_not_move_keeps_one_mask_across_frames_and_damage_rectangles() {
    let Some(context) = context() else { return };
    let mut frames = FrameRenderer::new();
    let mut scene = scene_at(0, 1.0);
    // Keep only the triangle, and add a rectangle that changes, so the path is redrawn from damage.
    scene.commands = vec![scene.commands.pop().expect("the path")];
    let baseline = scene.clone();
    frames.render(&context, &scene);
    for step in 0..20 {
        let mut next = baseline.clone();
        next.commands.push(rect(
            Rect::new(58.0, 134.0 + (step % 3) as f32, 4.0, 4.0),
            elg_geometry::CornerRadii::default(),
            fill(1.0, 0.0, 0.0),
        ));
        frames.render(&context, &next);
    }
    assert_eq!(
        frames.renderer().masks().len(),
        1,
        "the unchanged path is prepared once"
    );
}

#[test]
fn a_backdrop_reads_current_pixels_whichever_order_the_damage_rectangles_are_drawn_in() {
    let Some(context) = context() else { return };
    // A wide backdrop blur (sigma 20) between two tall thin strips that change, 30 points away on
    // each side. Merging keeps the strips and the panel apart (their bounding boxes are far larger
    // than the areas), and each strip adds about 2% of its change to the panel, which is several
    // levels, so a panel drawn before a strip would read stale pixels and differ.
    let make = |shade: f32| {
        let square = elg_geometry::CornerRadii::default();
        let panel = rect(
            Rect::new(190.0, 90.0, 20.0, 20.0),
            square,
            ShapeStyle::Backdrop(BackdropFill {
                blur: 40.0,
                ..Default::default()
            }),
        );
        let left = rect(
            Rect::new(156.0, 20.0, 4.0, 160.0),
            square,
            fill(shade, 0.0, 0.0),
        );
        let right = rect(
            Rect::new(240.0, 20.0, 4.0, 160.0),
            square,
            fill(0.0, shade, 0.0),
        );
        let base = rect(
            Rect::new(0.0, 0.0, 400.0, 200.0),
            square,
            fill(0.9, 0.9, 0.9),
        );
        Scene {
            size: Size::new(400.0, 200.0),
            scale: 1.0,
            background: Color::WHITE,
            commands: vec![base, left, right, panel],
        }
    };
    let (old, new) = (make(0.2), make(1.0));
    let damage = elg_render::display::damage(Some(&old), &new);
    assert_eq!(
        damage.rects.len(),
        3,
        "the test needs three separate rectangles: {damage:?}"
    );
    let reversed = elg_render::display::Damage {
        rects: damage.rects.iter().rev().copied().collect(),
    };

    let whole = elg_render::gpu::Target::offscreen(&context, 400, 200);
    elg_render::gpu::Renderer::new().render(&context, &new, &whole);
    let expected = whole.read_pixels(&context);
    for (name, order) in [("as damaged", &damage), ("reversed", &reversed)] {
        let mut renderer = elg_render::gpu::Renderer::new();
        let target = elg_render::gpu::Target::offscreen(&context, 400, 200);
        renderer.render(&context, &old, &target);
        renderer.render_damage(&context, &new, &target, order);
        let got = target.read_pixels(&context);
        let difference = largest_difference(&got, &expected);
        assert!(
            difference <= 1,
            "{name}: off by {difference}, differs in {}",
            where_differs_in(&got, &expected, 400)
        );
    }
}

fn where_differs_in(a: &[u8], b: &[u8], width: usize) -> String {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (i, (p, q)) in a.chunks(4).zip(b.chunks(4)).enumerate() {
        if p.iter().zip(q).any(|(x, y)| x.abs_diff(*y) > 1) {
            let (x, y) = (i % width, i / width);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    format!("x {x0}..={x1}, y {y0}..={y1}")
}

#[test]
fn text_that_changes_is_drawn_only_where_it_changed_and_matches_a_whole_frame() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);

    let words = [
        "Alpha",
        "Bravo beta",
        "Charlie",
        "Delta delta delta",
        "Echo",
    ];

    let mut partial = FrameRenderer::new();
    let mut whole = FrameRenderer::new();

    partial.set_fonts(fonts.clone());
    whole.set_fonts(fonts.clone());
    whole.set_full_redraw(true);

    for (step, word) in words.iter().enumerate() {
        let moved = step as f32 * 3.5;

        let commands = vec![
            // Text that never changes, and text that changes and moves by fractions of a pixel.
            text(
                &fonts,
                ids[0],
                "Fixed line of text",
                18.0,
                (6.0, 24.0),
                Color::WHITE,
            ),
            text(
                &fonts,
                ids[0],
                word,
                22.0,
                (6.0 + moved, 60.0),
                fill(1.0, 0.8, 0.2),
            ),
            rect(
                Rect::new(150.0, 40.0 + moved, 30.0, 20.0),
                elg_geometry::CornerRadii::all(4.0),
                fill(0.2, 0.5, 1.0),
            ),
        ];

        let scene = Scene {
            size: Size::new(200.0, 90.0),
            scale: 1.0,
            background: Color::BLACK,
            commands,
        };

        let outcome = partial.render(&context, &scene);
        whole.render(&context, &scene);

        let a = pixels(&context, &partial);
        let b = pixels(&context, &whole);

        let difference = largest_difference(&a, &b);

        assert!(
            difference <= 1,
            "step {step}: off by {difference}, differs in {}, damage {outcome:?}",
            where_differs_in(&a, &b, 200)
        );

        if step > 0 {
            let FrameOutcome::Drawn(damage) = outcome else {
                panic!("step {step}: the text changed, so something is drawn");
            };

            assert!(
                damage.area() < 200 * 90,
                "step {step}: only part of the window: {damage:?}"
            );
        }
    }
}

#[test]
fn big_text_whose_glyphs_overhang_their_advance_is_cleared_when_it_changes() {
    let Some(context) = context() else { return };
    let (fonts, ids) = fonts(1);

    let mut partial = FrameRenderer::new();
    let mut whole = FrameRenderer::new();

    partial.set_fonts(fonts.clone());
    whole.set_fonts(fonts.clone());
    whole.set_full_redraw(true);

    // At 96 points the overhang of f, j and A past their advance is several pixels. The text changes
    // to letters that do not cover it, at a fractional position.
    for (step, word) in ["jAfj", "xxxxx", "jfjAf"].iter().enumerate() {
        let commands = vec![text(
            &fonts,
            ids[0],
            word,
            96.0,
            (12.3, 110.0),
            Color::WHITE,
        )];

        let scene = Scene {
            size: Size::new(400.0, 140.0),
            scale: 1.0,
            background: Color::BLACK,
            commands,
        };

        partial.render(&context, &scene);
        whole.render(&context, &scene);

        let a = pixels(&context, &partial);
        let b = pixels(&context, &whole);
        let difference = largest_difference(&a, &b);

        assert!(
            difference <= 1,
            "step {step} ({word}): off by {difference}, differs in {}",
            where_differs_in(&a, &b, 400)
        );
    }
}

#[test]
fn a_static_blurred_layer_behind_changing_content_matches_a_whole_frame() {
    let Some(context) = context() else { return };
    let mut partial = FrameRenderer::new();
    let mut whole = FrameRenderer::new();
    whole.set_full_redraw(true);

    let glow = layer(
        Rect::new(40.0, 20.0, 120.0, 120.0),
        None,
        24.0,
        BlendMode::Normal,
        None,
        vec![rect(
            Rect::new(40.0, 20.0, 120.0, 120.0),
            CornerRadii::all(60.0),
            fill(0.2, 0.5, 1.0),
        )],
    );

    for step in 0..5 {
        let moving_a = rect(
            Rect::new(20.0 + step as f32 * 8.0, 30.0, 16.0, 16.0),
            CornerRadii::all(4.0),
            fill(1.0, 0.3, 0.2),
        );
        let moving_b = rect(
            Rect::new(150.0 - step as f32 * 6.0, 110.0, 18.0, 14.0),
            CornerRadii::all(4.0),
            fill(0.3, 0.9, 0.4),
        );
        let scene = Scene {
            size: Size::new(WIDTH, HEIGHT),
            scale: 1.0,
            background: Color::BLACK,
            commands: vec![glow.clone(), moving_a, moving_b],
        };
        partial.render(&context, &scene);
        whole.render(&context, &scene);

        let a = pixels(&context, &partial);
        let b = pixels(&context, &whole);
        let difference = largest_difference(&a, &b);
        assert!(
            difference <= 1,
            "step {step}: off by {difference}, differs in {}",
            where_differs(&a, &b, 1.0)
        );
    }
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

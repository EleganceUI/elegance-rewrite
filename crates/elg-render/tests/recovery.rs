//! A lost device is replaced, what was made on it is made again, and the window is drawn whole.

mod common;

use common::*;
use elg_geometry::{CornerRadii, FillRule, Point, Rect, Size};
use elg_paint::Color;
use elg_render::display::{Command, Image, ImageCommand, Layer, Scene};
use elg_render::gpu::{EffectsSetting, FrameOutcome, FrameRenderer, Renderer, Target};

/// A scene that makes something of every kind on the device: glyph fields on the atlas, a path
/// mask, an image texture, and a layer.
fn busy_scene(fonts: &elg_text::FontLibrary, font: elg_text::FontId) -> Scene {
    let triangle = [(0.0, 20.0), (10.0, 0.0), (20.0, 20.0)];

    let picture = Image::new(
        2,
        2,
        vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
        ],
    );

    let commands = vec![
        text(fonts, font, "Recover", 24.0, (4.0, 4.0), Color::WHITE),
        path(
            &[&triangle],
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Point::new(80.0, 10.0),
            Color::rgb(0.0, 1.0, 0.0),
            FillRule::NonZero,
        ),
        Command::Image(ImageCommand {
            rect: Rect::new(110.0, 10.0, 20.0, 20.0),
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            image: picture,
            opacity: 1.0,
            interpolation: elg_render::display::ImageInterpolation::Linear,
            tint: None,
        }),
        layer(
            Rect::new(4.0, 40.0, 60.0, 20.0),
            0.5,
            vec![rect(
                Rect::new(4.0, 40.0, 60.0, 20.0),
                CornerRadii::all(5.0),
                Color::WHITE,
            )],
        ),
    ];

    Scene {
        size: Size::new(140.0, 70.0),
        scale: 1.0,
        background: Color::BLACK,
        commands,
    }
}

fn pixels_of(frames: &FrameRenderer, context: &elg_render::gpu::GpuContext) -> Vec<u8> {
    frames
        .image()
        .expect("a frame was drawn")
        .read_pixels(context)
}

#[test]
fn after_a_lost_device_the_same_frames_are_drawn_again_on_the_new_one() {
    let Some(mut context) = context() else { return };
    let (fonts, ids) = fonts(1);
    let scene = busy_scene(&fonts, ids[0]);

    let mut frames = FrameRenderer::new();
    frames.set_fonts(fonts.clone());

    // The reference: what a renderer that never met a lost device draws.
    let target = Target::offscreen(&context, 140, 70);
    let mut fresh = Renderer::new();
    fresh.set_fonts(fonts.clone());
    fresh.render(&context, &scene, &target);
    let expected = target.read_pixels(&context);

    assert!(matches!(
        frames.render(&context, &scene),
        FrameOutcome::Drawn(_)
    ));
    assert_eq!(pixels_of(&frames, &context), expected);

    assert!(
        !context.recover().unwrap(),
        "nothing was lost, so nothing is replaced"
    );
    assert_eq!(context.generation(), 0);

    // The device is lost.
    context.lose_device();
    assert!(context.errors().device_lost());

    assert!(context.recover().unwrap(), "a new device is made");
    assert_eq!(context.generation(), 1);
    assert!(!context.errors().device_lost());

    // The same scene is not "unchanged": the window is drawn whole on the new device.
    let outcome = frames.render(&context, &scene);

    let FrameOutcome::Drawn(damage) = outcome else {
        panic!("a frame after a lost device must be drawn: {outcome:?}");
    };

    assert_eq!(damage.area(), 140 * 70, "the whole window");
    assert_eq!(
        pixels_of(&frames, &context),
        expected,
        "and it looks as it did"
    );

    // What the renderer made for the old device is gone and was made again, not kept twice.
    assert_eq!(frames.renderer().masks().len(), 1);
    assert_eq!(frames.renderer().textures().len(), 1);
    assert!(frames.renderer().atlas().is_some());

    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn a_plain_renderer_also_starts_again_on_a_new_device() {
    let Some(mut context) = context() else { return };
    let (fonts, ids) = fonts(1);
    let scene = busy_scene(&fonts, ids[0]);

    let mut renderer = Renderer::new();
    renderer.set_fonts(fonts);

    let before = Target::offscreen(&context, 140, 70);
    renderer.render(&context, &scene, &before);
    let expected = before.read_pixels(&context);

    context.lose_device();
    context.recover().unwrap();

    let after = Target::offscreen(&context, 140, 70);
    renderer.render(&context, &scene, &after);

    assert_eq!(after.read_pixels(&context), expected);
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn losing_the_device_twice_is_recovered_twice() {
    let Some(mut context) = context() else { return };
    let (fonts, ids) = fonts(1);
    let scene = busy_scene(&fonts, ids[0]);

    let mut frames = FrameRenderer::new();
    frames.set_fonts(fonts);
    frames.render(&context, &scene);

    for round in 1..=2 {
        context.lose_device();
        assert!(context.recover().unwrap());
        assert_eq!(context.generation(), round);

        assert!(matches!(
            frames.render(&context, &scene),
            FrameOutcome::Drawn(_)
        ));
    }

    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

/// Drawing on a device that is lost makes errors that the context counts, and not a panic: a frame
/// that has a blur, quads and a path is asked for on it, and the one after recovery is right.
#[test]
fn a_frame_drawn_on_a_lost_device_is_not_a_panic_and_the_next_one_is_right() {
    let Some(mut context) = context_with(EffectsSetting::Full) else {
        return;
    };
    let (fonts, ids) = fonts(1);
    let mut scene = busy_scene(&fonts, ids[0]);

    scene.commands.push(Command::Layer(Box::new(Layer {
        bounds: Rect::new(70.0, 40.0, 40.0, 20.0),
        opacity: 1.0,
        shadow: None,
        inner_shadow: None,
        blur: 6.0,
        blur_opaque: false,
        color_matrix: None,
        blend: elg_paint::BlendMode::Normal,
        transform: None,
        mask: None,
        children: vec![rect(
            Rect::new(70.0, 40.0, 40.0, 20.0),
            CornerRadii::default(),
            Color::rgb(1.0, 0.0, 0.0),
        )],
    })));

    let mut renderer = Renderer::new();
    renderer.set_fonts(fonts);

    let target = Target::offscreen(&context, 140, 70);
    renderer.render(&context, &scene, &target);
    let expected = target.read_pixels(&context);

    context.lose_device();

    // The device is gone: nothing here can be drawn, and nothing is a panic.
    let lost = Target::offscreen(&context, 140, 70);
    renderer.render(&context, &scene, &lost);

    assert!(context.errors().device_lost());

    // What cannot be read is black, and not a wait that does not end or a panic.
    let blank = lost.read_pixels(&context);

    assert_eq!(blank.len(), 140 * 70 * 4);
    assert!(blank.iter().all(|byte| *byte == 0));

    assert!(context.recover().unwrap());

    let after = Target::offscreen(&context, 140, 70);
    renderer.render(&context, &scene, &after);

    assert_eq!(after.read_pixels(&context), expected);
}

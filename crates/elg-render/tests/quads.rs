//! Rectangles, gradients, borders, shadows and clips, checked against values worked out by hand.
//!
//! Pixels are read back as sRGB-encoded bytes. Shaders output premultiplied linear colour and the
//! target encodes it, so white over black is 255, and 50% white over black is 188 (linear 0.5).

use elg_geometry::{CornerRadii, Rect, Size};
use elg_paint::{Color, GradientStop, LinearGradient, ShapeStyle, Stops, UnitPoint};
use elg_render::display::{BoxShadowCommand, Clip, Command, RectCommand, Scene};
use elg_render::gpu::{EffectsSetting, GpuContext, GpuOptions, Renderer, Target};

fn context() -> Option<GpuContext> {
    // ELG_GPU_SOFTWARE=1 runs on the CPU adapter; these tests check full effects either way.
    match GpuContext::new(GpuOptions {
        effects: EffectsSetting::Full,
        ..GpuOptions::from_env()
    }) {
        Ok(context) => {
            eprintln!("adapter: {} ({:?})", context.info().name, context.kind());
            Some(context)
        }
        Err(error) => {
            assert!(
                std::env::var("ELG_GPU_REQUIRED").is_err(),
                "no adapter, and ELG_GPU_REQUIRED is set: {error}"
            );
            eprintln!("skipping: {error}");
            None
        }
    }
}

fn rect(rect: Rect, radii: CornerRadii, fill: impl Into<ShapeStyle>) -> Command {
    Command::Rect(RectCommand {
        rect,
        radii,
        fill: fill.into(),
        border: Color::CLEAR,
        border_width: 0.0,
    })
}

fn scene(width: u32, height: u32, commands: Vec<Command>) -> Scene {
    Scene {
        size: Size::new(width as f32, height as f32),
        scale: 1.0,
        background: Color::BLACK,
        commands,
    }
}

struct Frame {
    pixels: Vec<u8>,
    width: usize,
}

impl Frame {
    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.width + x) * 4;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }
}

fn draw(context: &GpuContext, scene: &Scene) -> Frame {
    let (w, h) = (scene.size.width as u32, scene.size.height as u32);
    let target = Target::offscreen(context, w, h);
    let report = Renderer::new().render(context, scene, &target);
    assert_eq!(report.unsupported, 0);
    let frame = Frame {
        pixels: target.read_pixels(context),
        width: w as usize,
    };
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
    frame
}

fn near(actual: u8, expected: u8, tolerance: u8) -> bool {
    actual.abs_diff(expected) <= tolerance
}

#[test]
fn a_rectangle_covers_its_pixels_and_leaves_the_rest_alone() {
    let Some(context) = context() else { return };
    let s = scene(
        8,
        8,
        vec![rect(
            Rect::new(2.0, 2.0, 4.0, 4.0),
            CornerRadii::default(),
            Color::WHITE,
        )],
    );
    let frame = draw(&context, &s);
    assert_eq!(frame.at(3, 3), [255, 255, 255, 255]);
    assert_eq!(frame.at(0, 0), [0, 0, 0, 255]);
    assert_eq!(frame.at(1, 3), [0, 0, 0, 255]);
    assert_eq!(frame.at(6, 3), [0, 0, 0, 255]);
}

#[test]
fn an_edge_through_a_pixel_covers_it_in_proportion() {
    let Some(context) = context() else { return };
    // The edge at x = 2.5 covers half of pixel 2; half coverage of white is 0.5 linear, which is 188.
    let s = scene(
        8,
        4,
        vec![rect(
            Rect::new(2.5, 0.0, 4.0, 4.0),
            CornerRadii::default(),
            Color::WHITE,
        )],
    );
    let frame = draw(&context, &s);
    assert!(near(frame.at(2, 2)[0], 188, 3), "{:?}", frame.at(2, 2));
    assert_eq!(frame.at(3, 2)[0], 255);
    assert_eq!(frame.at(1, 2)[0], 0);
}

#[test]
fn rounded_corners_leave_the_corner_pixel_empty() {
    let Some(context) = context() else { return };
    let s = scene(
        16,
        16,
        vec![rect(
            Rect::new(0.0, 0.0, 16.0, 16.0),
            CornerRadii::all(8.0),
            Color::WHITE,
        )],
    );
    let frame = draw(&context, &s);
    assert_eq!(frame.at(0, 0)[0], 0);
    assert_eq!(frame.at(8, 8)[0], 255);
    assert!(
        frame.at(8, 0)[0] > 200,
        "the middle of the top edge is inside the circle"
    );
}

#[test]
fn a_translucent_fill_blends_in_linear_light() {
    let Some(context) = context() else { return };
    let s = scene(
        4,
        4,
        vec![rect(
            Rect::new(0.0, 0.0, 4.0, 4.0),
            CornerRadii::default(),
            Color::WHITE.with_alpha(0.5),
        )],
    );
    let frame = draw(&context, &s);
    assert!(near(frame.at(1, 1)[0], 188, 2), "{:?}", frame.at(1, 1));
}

#[test]
fn a_border_is_drawn_inside_the_edge() {
    let Some(context) = context() else { return };
    let command = Command::Rect(RectCommand {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        radii: CornerRadii::default(),
        fill: ShapeStyle::Color(Color::CLEAR),
        border: Color::rgb(1.0, 0.0, 0.0),
        border_width: 2.0,
    });
    let frame = draw(&context, &scene(10, 10, vec![command]));
    assert_eq!(frame.at(0, 5), [255, 0, 0, 255]);
    assert_eq!(frame.at(1, 5), [255, 0, 0, 255]);
    assert_eq!(frame.at(2, 5), [0, 0, 0, 255]);
    assert_eq!(frame.at(5, 5), [0, 0, 0, 255]);
}

#[test]
fn a_gradient_mixes_stops_in_srgb() {
    let Some(context) = context() else { return };
    let gradient = ShapeStyle::Linear(LinearGradient {
        stops: Stops::evenly(&[Color::BLACK, Color::WHITE]),
        start: UnitPoint::LEADING,
        end: UnitPoint::TRAILING,
    });
    let s = scene(
        100,
        4,
        vec![rect(
            Rect::new(0.0, 0.0, 100.0, 4.0),
            CornerRadii::default(),
            gradient,
        )],
    );
    let frame = draw(&context, &s);
    // Pixel centres sit at x + 0.5, so pixel 49 is exactly half way: sRGB 0.5, about 128.
    assert!(near(frame.at(49, 1)[0], 128, 3), "{:?}", frame.at(49, 1));
    assert!(frame.at(10, 1)[0] < frame.at(50, 1)[0] && frame.at(50, 1)[0] < frame.at(90, 1)[0]);
    assert!(frame.at(0, 1)[0] < 8 && frame.at(99, 1)[0] > 247);
}

#[test]
fn a_gradient_with_more_stops_than_a_row_of_the_table_holds_is_read_from_the_next_row() {
    let Some(context) = context() else { return };

    // 600 stops are 1200 entries of the table, which has 1024 to a row: the last stops are on the
    // second row. Red up to stop 550, then blue.
    let stops: Vec<GradientStop> = (0..600)
        .map(|i| {
            let color = if i < 550 {
                Color::new(1.0, 0.0, 0.0, 1.0)
            } else {
                Color::new(0.0, 0.0, 1.0, 1.0)
            };

            GradientStop::new(color, i as f32 / 599.0)
        })
        .collect();
    let gradient = ShapeStyle::Linear(LinearGradient {
        stops: Stops(stops),
        start: UnitPoint::LEADING,
        end: UnitPoint::TRAILING,
    });
    let s = scene(
        100,
        4,
        vec![rect(
            Rect::new(0.0, 0.0, 100.0, 4.0),
            CornerRadii::default(),
            gradient,
        )],
    );
    let frame = draw(&context, &s);

    assert_eq!(frame.at(20, 1)[..3], [255, 0, 0], "{:?}", frame.at(20, 1));
    assert_eq!(frame.at(80, 1)[..3], [255, 0, 0], "{:?}", frame.at(80, 1));
    assert_eq!(frame.at(97, 1)[..3], [0, 0, 255], "{:?}", frame.at(97, 1));
}

#[test]
fn a_subtle_gradient_is_dithered_across_rows_to_break_8bit_banding() {
    let Some(context) = context() else { return };

    // A narrow 4-step dark gradient across 200 pixels: without dithering, every vertical column
    // is a solid uniform stripe; with IGN dithering, fractional columns mix adjacent 8-bit levels.
    let start = Color::new(16.0 / 255.0, 16.0 / 255.0, 18.0 / 255.0, 1.0);
    let end = Color::new(20.0 / 255.0, 20.0 / 255.0, 22.0 / 255.0, 1.0);
    let gradient = ShapeStyle::Linear(LinearGradient {
        stops: Stops::evenly(&[start, end]),
        start: UnitPoint::LEADING,
        end: UnitPoint::TRAILING,
    });
    let s = scene(
        200,
        32,
        vec![rect(
            Rect::new(0.0, 0.0, 200.0, 32.0),
            CornerRadii::default(),
            gradient,
        )],
    );
    let frame = draw(&context, &s);

    // Column x = 25 is right around 16.5/255: rows should mix 16 and 17 rather than banding flat.
    let mut saw_low = false;
    let mut saw_high = false;

    for y in 0..32 {
        let r = frame.at(25, y)[0];

        assert!(
            (16..=17).contains(&r),
            "dithered pixel at (25, {y}) out of range: {r}"
        );
        saw_low |= r == 16;
        saw_high |= r == 17;
    }

    assert!(
        saw_low && saw_high,
        "expected column 25 to dither between 16 and 17"
    );
}

#[test]
fn a_clip_limits_what_is_drawn_and_a_circle_clip_rounds_it() {
    let Some(context) = context() else { return };
    let clip = Command::Clip(Clip {
        rect: Rect::new(0.0, 0.0, 8.0, 16.0),
        radii: CornerRadii::default(),
        children: vec![rect(
            Rect::new(0.0, 0.0, 16.0, 16.0),
            CornerRadii::default(),
            Color::WHITE,
        )],
    });
    let frame = draw(&context, &scene(16, 16, vec![clip]));
    assert_eq!(frame.at(4, 8)[0], 255);
    assert_eq!(frame.at(12, 8)[0], 0);

    let round = Command::Clip(Clip {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        radii: CornerRadii::all(8.0),
        children: vec![rect(
            Rect::new(0.0, 0.0, 16.0, 16.0),
            CornerRadii::default(),
            Color::WHITE,
        )],
    });
    let frame = draw(&context, &scene(16, 16, vec![round]));
    assert_eq!(frame.at(0, 0)[0], 0);
    assert_eq!(frame.at(8, 8)[0], 255);
}

#[test]
fn a_box_shadow_is_half_strength_at_the_edge_and_fades_outward() {
    let Some(context) = context() else { return };
    let shadow = Command::BoxShadow(BoxShadowCommand {
        rect: Rect::new(32.0, 8.0, 64.0, 48.0),
        radii: CornerRadii::default(),
        color: Color::WHITE,
        radius: 12.0,
    });
    let frame = draw(&context, &scene(128, 64, vec![shadow]));
    // Half way up the left edge a Gaussian edge is half strength: 0.5 linear is 188.
    assert!(near(frame.at(32, 32)[0], 188, 6), "{:?}", frame.at(32, 32));
    assert_eq!(frame.at(64, 32)[0], 255);
    assert!(frame.at(20, 32)[0] < frame.at(28, 32)[0]);
    assert_eq!(frame.at(0, 32)[0], 0);
}

#[test]
fn no_pipeline_exists_before_the_first_frame() {
    let Some(context) = context() else { return };
    let mut renderer = Renderer::new();
    assert!(!renderer.has_quad_pipeline());
    let target = Target::offscreen(&context, 4, 4);
    renderer.render(&context, &scene(4, 4, vec![]), &target);
    assert!(renderer.has_quad_pipeline());
}

/// An opaque white texel beside transparent red ones (or a checkerboard of them). Filtered with
/// straight alpha, the red would tint the pixels between the white texels.
fn white_beside_clear_red(
    width: u32,
    height: u32,
    checkered: bool,
) -> std::sync::Arc<elg_render::display::Image> {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let white = if checkered { (x + y) % 2 == 0 } else { x == 0 };
            let v = if white { 255 } else { 0 };
            rgba.extend_from_slice(&[255, v, v, v]);
        }
    }
    elg_render::display::Image::new(width, height, rgba)
}

fn gray(pixel: [u8; 4]) -> bool {
    pixel[0].abs_diff(pixel[1]) <= 2 && pixel[1].abs_diff(pixel[2]) <= 2
}

fn image(rect: Rect, image: std::sync::Arc<elg_render::display::Image>) -> Command {
    Command::Image(elg_render::display::ImageCommand {
        rect,
        uv: Rect::new(0.0, 0.0, 1.0, 1.0),
        image,
        opacity: 1.0,
        interpolation: elg_render::display::ImageInterpolation::Linear,
        tint: None,
    })
}

#[test]
fn images_are_filtered_with_premultiplied_alpha_when_drawn_larger() {
    let Some(context) = context() else { return };
    let s = scene(
        100,
        10,
        vec![image(
            Rect::new(0.0, 0.0, 100.0, 10.0),
            white_beside_clear_red(2, 1, false),
        )],
    );
    let frame = draw(&context, &s);
    let between = frame.at(50, 5);
    assert!(
        between[1] > 60 && between[1] < 240,
        "partly white: {between:?}"
    );
    for x in 0..100 {
        assert!(gray(frame.at(x, 5)), "x = {x}: {:?}", frame.at(x, 5));
    }
}

#[test]
fn images_are_filtered_with_premultiplied_alpha_when_drawn_smaller_through_their_mipmaps() {
    let Some(context) = context() else { return };
    let s = scene(
        4,
        4,
        vec![image(
            Rect::new(0.0, 0.0, 4.0, 4.0),
            white_beside_clear_red(64, 64, true),
        )],
    );
    let frame = draw(&context, &s);
    let average = frame.at(2, 2);
    assert!(average[1] > 60, "{average:?}");
    assert!(gray(average), "{average:?}");
}

#[test]
fn an_image_draws_with_its_opacity_and_each_image_keeps_its_own_texture() {
    let Some(context) = context() else { return };
    let white = elg_render::display::Image::new(1, 1, vec![255, 255, 255, 255]);
    let blue = elg_render::display::Image::new(1, 1, vec![0, 0, 255, 255]);
    let faded = Command::Image(elg_render::display::ImageCommand {
        rect: Rect::new(4.0, 0.0, 4.0, 4.0),
        uv: Rect::new(0.0, 0.0, 1.0, 1.0),
        image: white.clone(),
        opacity: 0.5,
        interpolation: elg_render::display::ImageInterpolation::Linear,
        tint: None,
    });
    let s = scene(
        8,
        4,
        vec![
            image(Rect::new(0.0, 0.0, 4.0, 4.0), blue.clone()),
            faded,
            image(Rect::new(0.0, 0.0, 2.0, 2.0), white),
        ],
    );
    let target = Target::offscreen(&context, 8, 4);
    let mut renderer = Renderer::new();
    renderer.render(&context, &s, &target);
    let frame = Frame {
        pixels: target.read_pixels(&context),
        width: 8,
    };
    assert_eq!(frame.at(3, 3), [0, 0, 255, 255]);
    assert_eq!(frame.at(0, 0), [255, 255, 255, 255]);
    assert!(
        near(frame.at(6, 2)[0], 188, 2),
        "half-opaque white over black: {:?}",
        frame.at(6, 2)
    );
    assert_eq!(
        renderer.textures().len(),
        2,
        "one texture per distinct image"
    );
    renderer.render(&context, &s, &target);
    assert_eq!(renderer.textures().len(), 2, "drawing again reuses them");
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn nearest_interpolation_keeps_hard_pixel_edges_without_blending_neighbours() {
    let Some(context) = context() else { return };
    // 2x1 pixel art: left red, right blue.
    let sprite = elg_render::display::Image::new(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]);
    let s = scene(
        20,
        10,
        vec![Command::Image(elg_render::display::ImageCommand {
            rect: Rect::new(0.0, 0.0, 20.0, 10.0),
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            image: sprite.clone(),
            opacity: 1.0,
            interpolation: elg_render::display::ImageInterpolation::Nearest,
            tint: None,
        })],
    );
    let frame = draw(&context, &s);
    // Pixels right beside the centre boundary must stay pure red / pure blue, never blended purple.
    assert_eq!(frame.at(9, 5), [255, 0, 0, 255]);
    assert_eq!(frame.at(10, 5), [0, 0, 255, 255]);

    // Drawing the same image once with Nearest and once with Linear shares one cached texture.
    let both = scene(
        40,
        10,
        vec![
            Command::Image(elg_render::display::ImageCommand {
                rect: Rect::new(0.0, 0.0, 20.0, 10.0),
                uv: Rect::new(0.0, 0.0, 1.0, 1.0),
                image: sprite.clone(),
                opacity: 1.0,
                interpolation: elg_render::display::ImageInterpolation::Nearest,
                tint: None,
            }),
            Command::Image(elg_render::display::ImageCommand {
                rect: Rect::new(20.0, 0.0, 20.0, 10.0),
                uv: Rect::new(0.0, 0.0, 1.0, 1.0),
                image: sprite,
                opacity: 1.0,
                interpolation: elg_render::display::ImageInterpolation::Linear,
                tint: None,
            }),
        ],
    );
    let target = Target::offscreen(&context, 40, 10);
    let mut renderer = Renderer::new();
    renderer.render(&context, &both, &target);
    let combined = Frame {
        pixels: target.read_pixels(&context),
        width: 40,
    };
    assert_eq!(combined.at(9, 5), [255, 0, 0, 255]);
    assert_eq!(combined.at(10, 5), [0, 0, 255, 255]);
    // Linear side blends red and blue across the seam.
    let linear_seam = combined.at(30, 5);
    assert!(
        linear_seam[0] > 40 && linear_seam[2] > 40,
        "expected linear blend across seam: {linear_seam:?}"
    );
    assert_eq!(renderer.textures().len(), 1);
}

#[test]
fn template_tint_replaces_rgb_while_preserving_image_alpha() {
    let Some(context) = context() else { return };
    // 2x1 mask: left opaque black (alpha 255), right transparent white (alpha 0).
    let mask = elg_render::display::Image::new(2, 1, vec![0, 0, 0, 255, 255, 255, 255, 0]);
    let s = scene(
        8,
        4,
        vec![Command::Image(elg_render::display::ImageCommand {
            rect: Rect::new(0.0, 0.0, 8.0, 4.0),
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            image: mask,
            opacity: 1.0,
            interpolation: elg_render::display::ImageInterpolation::Nearest,
            tint: Some(Color::rgb(0.0, 1.0, 0.0)),
        })],
    );
    let frame = draw(&context, &s);
    // Opaque black mask pixel becomes pure green; transparent pixel stays background black.
    assert_eq!(frame.at(1, 2), [0, 255, 0, 255]);
    assert_eq!(frame.at(6, 2), [0, 0, 0, 255]);
}

#[test]
fn image_uv_subrect_draws_only_the_cropped_quadrant() {
    let Some(context) = context() else { return };
    // 2x2 sprite sheet: TL red, TR green, BL blue, BR yellow.
    let sheet = elg_render::display::Image::new(
        2,
        2,
        vec![
            255, 0, 0, 255, 0, 255, 0, 255, // top row
            0, 0, 255, 255, 255, 255, 0, 255, // bottom row
        ],
    );
    let s = scene(
        8,
        8,
        vec![Command::Image(elg_render::display::ImageCommand {
            rect: Rect::new(0.0, 0.0, 8.0, 8.0),
            uv: Rect::new(0.5, 0.5, 0.5, 0.5),
            image: sheet,
            opacity: 1.0,
            interpolation: elg_render::display::ImageInterpolation::Nearest,
            tint: None,
        })],
    );
    let frame = draw(&context, &s);
    assert_eq!(frame.at(1, 1), [255, 255, 0, 255]);
    assert_eq!(frame.at(6, 6), [255, 255, 0, 255]);
}

//! Helpers shared by the GPU tests: a context that follows `ELG_GPU_SOFTWARE`, scenes, and pixels.
#![allow(dead_code)]

use elg_geometry::{CornerRadii, FillRule, Point, Polyline, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_render::display::{Command, PathCommand, RectCommand, Scene, Scroll};
use elg_render::gpu::{EffectsSetting, GpuContext, GpuOptions, Renderer, Target};
use std::sync::Arc;

/// A context for full effects, on the CPU adapter when `ELG_GPU_SOFTWARE=1`. `None` when the
/// machine has no adapter, so the test skips.
pub fn context() -> Option<GpuContext> {
    context_with(EffectsSetting::Full)
}

pub fn context_with(effects: EffectsSetting) -> Option<GpuContext> {
    match GpuContext::new(GpuOptions {
        effects,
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

pub fn rect(rect: Rect, radii: CornerRadii, fill: impl Into<ShapeStyle>) -> Command {
    Command::Rect(RectCommand {
        rect,
        radii,
        fill: fill.into(),
        border: Color::CLEAR,
        border_width: 0.0,
    })
}

pub fn path(
    polygons: &[&[(f32, f32)]],
    bounds: Rect,
    offset: Point,
    fill: impl Into<ShapeStyle>,
    rule: FillRule,
) -> Command {
    let polygons = polygons
        .iter()
        .map(|points| Polyline {
            points: points.iter().map(|&(x, y)| Point::new(x, y)).collect(),
            closed: true,
        })
        .collect();
    Command::Path(PathCommand {
        polygons: Arc::new(polygons),
        bounds,
        scale: 1.0,
        offset,
        fill: fill.into(),
        rule,
    })
}

pub fn scene(width: u32, height: u32, background: Color, commands: Vec<Command>) -> Scene {
    Scene {
        size: Size::new(width as f32, height as f32),
        scale: 1.0,
        background,
        commands,
    }
}

pub struct Frame {
    pub pixels: Vec<u8>,
    pub width: usize,
}

impl Frame {
    pub fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.width + x) * 4;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }
}

pub fn draw(context: &GpuContext, scene: &Scene) -> Frame {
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

pub fn near(actual: u8, expected: u8, tolerance: u8) -> bool {
    actual.abs_diff(expected) <= tolerance
}

/// A layer with only opacity: no effects.
pub fn layer(bounds: Rect, opacity: f32, children: Vec<Command>) -> Command {
    Command::Layer(Box::new(elg_render::display::Layer {
        bounds,
        opacity,
        shadow: None,
        inner_shadow: None,
        blur: 0.0,
        blur_opaque: false,
        color_matrix: None,
        blend: elg_paint::BlendMode::Normal,
        transform: None,
        mask: None,
        children,
    }))
}

pub const REGULAR: &[u8] =
    include_bytes!("../../../elg-text/tests/data/NotoSans-Regular-golden.ttf");

/// A font library holding the Noto Sans subset `copies` times, so each copy has its own glyphs on
/// the atlas page. Returns the library and the ids.
pub fn fonts(copies: usize) -> (Arc<elg_text::FontLibrary>, Vec<elg_text::FontId>) {
    let mut library = elg_text::FontLibrary::new();
    let mut ids = Vec::new();

    for index in 0..copies {
        let description = elg_text::FontDescription {
            family: format!("Noto Sans {index}"),
            weight: elg_text::Weight::REGULAR,
            italic: false,
        };

        ids.push(
            library
                .register(REGULAR, 0, description)
                .expect("the test font loads"),
        );
    }

    (Arc::new(library), ids)
}

/// A run of `text` in `font` at `size` points whose frame's top-left is at `(x, y)`, in `color`.
pub fn text(
    library: &elg_text::FontLibrary,
    font: elg_text::FontId,
    text: &str,
    size: f32,
    (x, y): (f32, f32),
    color: Color,
) -> Command {
    let layout = library
        .layout(text, &elg_text::LayoutOptions::new(font, size))
        .expect("the font is registered");

    elg_render::display::GlyphRun::from_layout(
        library,
        &layout,
        elg_text::FieldKind::Multi,
        size,
        color,
        elg_geometry::Point::new(x, y),
        layout.width(),
        elg_text::TextAlignment::Leading,
        1.0,
    )
    .into_iter()
    .next()
    .unwrap_or(Command::Glyphs(elg_render::display::GlyphRun {
        font,
        kind: elg_text::FieldKind::Multi,
        size,
        fill: elg_paint::ShapeStyle::Color(color),
        glyphs: Vec::new(),
        bounds: elg_geometry::Rect::default(),
        fill_bounds: None,
    }))
}

/// Draws `commands` with the fonts into a window of `width` by `height` at scale 1, over black.
pub fn draw_text(
    context: &elg_render::gpu::GpuContext,
    fonts: &Arc<elg_text::FontLibrary>,
    width: u32,
    height: u32,
    commands: Vec<Command>,
) -> Frame {
    let scene = scene(width, height, Color::BLACK, commands);
    let target = Target::offscreen(context, width, height);

    let mut renderer = Renderer::new();
    renderer.set_fonts(fonts.clone());
    renderer.render(context, &scene, &target);

    let frame = Frame {
        pixels: target.read_pixels(context),
        width: width as usize,
    };

    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );

    frame
}

/// The side of the window `scroll_scene` fills.
pub const SIDE: usize = 200;

/// A scroll view of forty rows in a 200 by 200 window, scrolled by `scrolled`, with one row red.
pub fn scroll_scene(scrolled: f32, changed_row: Option<usize>) -> Scene {
    let rows = (0..40)
        .map(|row| {
            let shade = if row % 2 == 0 { 0.2 } else { 0.8 };
            let color = if Some(row) == changed_row {
                Color::new(1.0, 0.0, 0.0, 1.0)
            } else {
                Color::new(shade, shade, 1.0, 1.0)
            };

            rect(
                Rect::new(4.0, 20.0 * row as f32 + 2.0, 192.0, 16.0),
                CornerRadii::all(4.0),
                color,
            )
        })
        .collect();

    let scroll = Command::Scroll(Scroll {
        id: 3,
        viewport: Rect::new(0.0, 0.0, SIDE as f32, SIDE as f32),
        offset: Point::new(0.0, scrolled),
        children: rows,
    });

    scene(SIDE as u32, SIDE as u32, Color::WHITE, vec![scroll])
}

/// The largest difference in any channel of two images.
pub fn largest_difference(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len());

    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

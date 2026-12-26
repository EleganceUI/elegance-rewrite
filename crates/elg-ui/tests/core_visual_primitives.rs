//! Tests for core visual primitives: gradient text, per-edge borders, 1-physical-pixel hairlines,
//! continuous squircle corners, and pure-Rust SVG parsing and rendering.

use elg_geometry::{BorderWidth, CornerRadii, CornerStyle, Edges, Point, ProposedSize, Rect, Size};
use elg_paint::{Color, LinearGradient, RadialGradient, ShapeStyle, UnitPoint};
use elg_reactive::State;
use elg_render::display::{Command, GlyphRun, PathCommand, RectCommand};
use elg_text::{FontDescription, FontLibrary, Weight};
use elg_ui::{
    ContentMode, DecorationExt, EffectsExt, EnvironmentValues, FontExt, Fonts, FontsKey,
    ForegroundKey, Image, IntoView, Mount, Rectangle, RunStyle, Shape, ShapeExt, StyledText, Svg,
    SvgDocument, Text, TextRun, TreeRef, VStack, View, ViewExt,
};
use std::sync::Arc;

const FONT: &[u8] = include_bytes!("../../elg-text/tests/data/NotoSans-Regular-golden.ttf");

fn env_with_fonts() -> EnvironmentValues {
    let mut library = FontLibrary::new();
    library
        .register(
            FONT,
            0,
            FontDescription {
                family: "Noto Sans".into(),
                weight: Weight::REGULAR,
                italic: false,
            },
        )
        .unwrap();
    let fonts = Fonts::new(Arc::new(library), "Noto Sans");
    let mut env = EnvironmentValues::new();
    env.set::<FontsKey>(Some(fonts));
    env
}

fn paint_in(
    view: &View,
    proposal: ProposedSize,
    scale: f32,
    env: EnvironmentValues,
) -> Vec<Command> {
    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, view, env);
    tree.size_that_fits(mounted.root(), proposal);
    tree.place(mounted.root(), Point::default(), proposal);
    tree.paint(mounted.root(), scale).commands
}

fn collect_glyphs<'a>(commands: &'a [Command], out: &mut Vec<&'a GlyphRun>) {
    for cmd in commands {
        match cmd {
            Command::Glyphs(run) => out.push(run),
            Command::Clip(c) => collect_glyphs(&c.children, out),
            Command::Layer(l) => collect_glyphs(&l.children, out),
            _ => {}
        }
    }
}

fn collect_rects<'a>(commands: &'a [Command], out: &mut Vec<&'a RectCommand>) {
    for cmd in commands {
        match cmd {
            Command::Rect(r) => out.push(r),
            Command::Clip(c) => collect_rects(&c.children, out),
            Command::Layer(l) => collect_rects(&l.children, out),
            _ => {}
        }
    }
}

fn collect_paths<'a>(commands: &'a [Command], out: &mut Vec<&'a PathCommand>) {
    for cmd in commands {
        match cmd {
            Command::Path(p) => out.push(p),
            Command::Clip(c) => collect_paths(&c.children, out),
            Command::Layer(l) => collect_paths(&l.children, out),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// 1. Gradient text
// ---------------------------------------------------------------------------

#[test]
fn text_and_styled_text_accept_gradient_foreground_styles() {
    let grad = LinearGradient::colors([Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0)])
        .from_to(UnitPoint::LEADING, UnitPoint::TRAILING);

    let view = Text::new("Gradient")
        .foreground_style(grad.clone())
        .underline(true)
        .into_view();
    let commands = paint_in(&view, ProposedSize::unspecified(), 1.0, env_with_fonts());

    let mut runs = Vec::new();
    collect_glyphs(&commands, &mut runs);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].fill, ShapeStyle::Linear(grad.clone()));

    let mut rects = Vec::new();
    collect_rects(&commands, &mut rects);
    assert_eq!(rects.len(), 1, "underline rect emitted");
    assert_eq!(rects[0].fill, ShapeStyle::Linear(grad.clone()));

    // StyledText base gradient and per-run gradient override.
    let radial = RadialGradient::colors([Color::WHITE, Color::BLACK]);
    let styled = StyledText::new([
        TextRun::new("base "),
        TextRun::new("radial").style(RunStyle::new().foreground_style(radial.clone())),
    ])
    .foreground_style(grad.clone())
    .into_view();
    let styled_cmds = paint_in(&styled, ProposedSize::unspecified(), 1.0, env_with_fonts());
    let mut styled_runs = Vec::new();
    collect_glyphs(&styled_cmds, &mut styled_runs);
    assert!(
        styled_runs
            .iter()
            .any(|r| r.fill == ShapeStyle::Linear(grad.clone()))
    );
    assert!(
        styled_runs
            .iter()
            .any(|r| r.fill == ShapeStyle::Radial(radial.clone()))
    );
}

#[test]
fn container_foreground_style_propagates_gradients_to_text_and_shapes() {
    let grad = LinearGradient::colors([Color::WHITE, Color::BLACK]);
    let view = VStack::new()
        .child(Text::new("Inherited"))
        .child(Rectangle.frame(20.0, 20.0))
        .into_view()
        .foreground_style(grad.clone());

    let commands = paint_in(&view, ProposedSize::unspecified(), 1.0, env_with_fonts());
    let mut runs = Vec::new();
    collect_glyphs(&commands, &mut runs);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].fill, ShapeStyle::Linear(grad.clone()));

    let mut rects = Vec::new();
    collect_rects(&commands, &mut rects);
    assert!(
        rects
            .iter()
            .any(|r| r.fill == ShapeStyle::Linear(grad.clone()))
    );
}

#[test]
fn text_foreground_style_updates_in_place_between_solid_and_gradient() {
    let use_grad = State::new(false);
    let grad = LinearGradient::colors([Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 1.0, 0.0)]);
    let grad_for_view = grad.clone();

    let view = Text::new("Dynamic")
        .foreground_style(move || {
            if use_grad.get() {
                ShapeStyle::Linear(grad_for_view.clone())
            } else {
                ShapeStyle::Color(Color::WHITE)
            }
        })
        .into_view();

    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &view, env_with_fonts());
    let proposal = ProposedSize::unspecified();
    tree.size_that_fits(mounted.root(), proposal);
    tree.place(mounted.root(), Point::default(), proposal);

    let cmds1 = tree.paint(mounted.root(), 1.0).commands;
    let mut runs1 = Vec::new();
    collect_glyphs(&cmds1, &mut runs1);
    assert_eq!(runs1[0].solid_color(), Some(Color::WHITE));

    use_grad.set(true);
    elg_reactive::flush_effects();

    let cmds2 = tree.paint(mounted.root(), 1.0).commands;
    let mut runs2 = Vec::new();
    collect_glyphs(&cmds2, &mut runs2);
    assert_eq!(runs2[0].fill, ShapeStyle::Linear(grad));
}

// ---------------------------------------------------------------------------
// 2. Per-edge borders and 1-physical-pixel hairlines
// ---------------------------------------------------------------------------

#[test]
fn border_edges_draws_only_selected_edges_without_corner_overlap() {
    let red = Color::new(1.0, 0.0, 0.0, 0.5);
    let view = Rectangle
        .fill(Color::CLEAR)
        .frame(100.0, 60.0)
        .border_edges(Edges::TOP | Edges::LEADING, red, 4.0);

    let cmds = paint_in(
        &view,
        ProposedSize::unspecified(),
        1.0,
        EnvironmentValues::new(),
    );
    let mut rects = Vec::new();
    collect_rects(&cmds, &mut rects);

    // Filter out the transparent background rect (if any) and verify the 2 border rects.
    let border_rects: Vec<_> = rects
        .into_iter()
        .filter(|r| r.fill == ShapeStyle::Color(red))
        .collect();
    assert_eq!(border_rects.len(), 2);

    // Top spans full width (0, 0, 100, 4).
    assert_eq!(border_rects[0].rect, Rect::new(0.0, 0.0, 100.0, 4.0));
    // Leading starts below top border (0, 4, 4, 56) so corners do not overlap and double-blend.
    assert_eq!(border_rects[1].rect, Rect::new(0.0, 4.0, 4.0, 56.0));
}

#[test]
fn hairline_borders_resolve_to_one_physical_pixel_at_any_scale() {
    let blue = Color::rgb(0.0, 0.0, 1.0);
    let view = Rectangle
        .fill(Color::CLEAR)
        .frame(80.0, 40.0)
        .hairline_border_edges(Edges::BOTTOM, blue);

    for scale in [1.0_f32, 1.5, 2.0, 3.0] {
        let cmds = paint_in(
            &view,
            ProposedSize::unspecified(),
            scale,
            EnvironmentValues::new(),
        );
        let mut rects = Vec::new();
        collect_rects(&cmds, &mut rects);
        let bottom = rects
            .into_iter()
            .find(|r| r.fill == ShapeStyle::Color(blue))
            .expect("bottom hairline rect");

        assert!(
            (bottom.rect.height * scale - 1.0).abs() < 1e-5,
            "scale {scale}: expected 1 physical pixel height, got {}",
            bottom.rect.height * scale
        );
        // Bottom edge sits on a whole physical pixel boundary.
        let py = bottom.rect.y * scale;
        assert!(
            (py - py.round()).abs() < 1e-4,
            "scale {scale}: hairline y={py} should align to integer pixel"
        );
    }

    // Whole-box hairline_border on Shape / DecorationExt also resolves to 1/scale.
    let box_view = Rectangle
        .fill(Color::CLEAR)
        .frame(50.0, 50.0)
        .hairline_border(blue);
    for scale in [1.0_f32, 1.5, 2.0, 3.0] {
        let cmds = paint_in(
            &box_view,
            ProposedSize::unspecified(),
            scale,
            EnvironmentValues::new(),
        );
        let mut rects = Vec::new();
        collect_rects(&cmds, &mut rects);
        let bordered = rects
            .into_iter()
            .find(|r| r.border == blue)
            .expect("bordered rect");
        assert!((bordered.border_width * scale - 1.0).abs() < 1e-5);
    }
}

#[test]
fn border_edges_supports_gradients_and_updates_in_place() {
    let grad = LinearGradient::colors([Color::WHITE, Color::BLACK]);
    let width = State::new(BorderWidth::Hairline);
    let view = Rectangle.fill(Color::CLEAR).frame(60.0, 30.0).border_edges(
        Edges::BOTTOM,
        grad.clone(),
        width,
    );

    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &view, EnvironmentValues::new());
    tree.size_that_fits(mounted.root(), ProposedSize::unspecified());
    tree.place(
        mounted.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );

    let cmds1 = tree.paint(mounted.root(), 2.0).commands;
    let mut rects1 = Vec::new();
    collect_rects(&cmds1, &mut rects1);
    let r1 = rects1
        .into_iter()
        .find(|r| r.fill == ShapeStyle::Linear(grad.clone()))
        .expect("gradient bottom edge");
    assert!((r1.rect.height - 0.5).abs() < 1e-5);

    width.set(BorderWidth::Points(3.0));
    elg_reactive::flush_effects();

    let cmds2 = tree.paint(mounted.root(), 2.0).commands;
    let mut rects2 = Vec::new();
    collect_rects(&cmds2, &mut rects2);
    let r2 = rects2
        .into_iter()
        .find(|r| r.fill == ShapeStyle::Linear(grad.clone()))
        .expect("updated gradient bottom edge");
    assert!((r2.rect.height - 3.0).abs() < 1e-5);
}

// ---------------------------------------------------------------------------
// 3. Continuous corners (squircles)
// ---------------------------------------------------------------------------

#[test]
fn continuous_rounded_rectangle_renders_as_path_and_clips_as_path_mask() {
    let card = Shape::continuous_rounded_rectangle(16.0)
        .fill(Color::rgb(0.2, 0.5, 0.9))
        .stroke_border(Color::WHITE, BorderWidth::Hairline)
        .frame(100.0, 100.0);

    let cmds = paint_in(
        &card,
        ProposedSize::unspecified(),
        2.0,
        EnvironmentValues::new(),
    );
    let mut paths = Vec::new();
    collect_paths(&cmds, &mut paths);
    assert_eq!(paths.len(), 2, "fill path and hairline stroke path");

    // Clipping with continuous_corner_radius emits a Layer with a path mask.
    let clipped = Rectangle
        .fill(Color::WHITE)
        .frame(80.0, 80.0)
        .continuous_corner_radius(16.0);
    let clip_cmds = paint_in(
        &clipped,
        ProposedSize::unspecified(),
        1.0,
        EnvironmentValues::new(),
    );
    let has_path_mask = clip_cmds.iter().any(|cmd| {
        matches!(
            cmd,
            Command::Layer(layer)
                if layer.mask.as_deref().is_some_and(|m| matches!(m, [Command::Path(_)]))
        )
    });
    assert!(
        has_path_mask,
        "continuous clip should use a vector path mask"
    );

    // Circular rounded_rectangle still stays on the analytic Rect fast path.
    let circular = Shape::rounded_rectangle(16.0)
        .fill(Color::WHITE)
        .frame(80.0, 80.0);
    let circ_cmds = paint_in(
        &circular,
        ProposedSize::unspecified(),
        1.0,
        EnvironmentValues::new(),
    );
    assert!(matches!(circ_cmds.as_slice(), [Command::Rect(_)]));

    // CornerRadii + CornerStyle API works.
    let asym = Shape::rounded_rectangle_with_style(
        CornerRadii {
            top_left: 12.0,
            top_right: 12.0,
            bottom_right: 0.0,
            bottom_left: 0.0,
        },
        CornerStyle::Continuous,
    )
    .fill(Color::WHITE)
    .frame(80.0, 40.0);
    let asym_cmds = paint_in(
        &asym,
        ProposedSize::unspecified(),
        1.0,
        EnvironmentValues::new(),
    );
    let mut asym_paths = Vec::new();
    collect_paths(&asym_cmds, &mut asym_paths);
    assert_eq!(asym_paths.len(), 1);
}

// ---------------------------------------------------------------------------
// 4. SVG vector parser & renderer
// ---------------------------------------------------------------------------

#[test]
fn svg_parses_all_core_shapes_gradients_transforms_and_current_color() {
    let markup = r##"
    <?xml version="1.0" encoding="UTF-8"?>
    <!-- sample logo -->
    <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="64" height="64">
      <defs>
        <linearGradient id="base">
          <stop offset="0%" stop-color="#ff0000" />
          <stop offset="100%" stop-color="rgb(0, 0, 255)" stop-opacity="0.8" />
        </linearGradient>
        <linearGradient id="diag" href="#base" x1="0" y1="0" x2="1" y2="1" />
        <radialGradient id="glow" cx="50%" cy="50%" r="50%">
          <stop offset="0" stop-color="white" />
          <stop offset="1" stop-color="currentColor" stop-opacity="0.5" />
        </radialGradient>
      </defs>
      <g transform="translate(10, 5) scale(0.8)" fill-opacity="0.9">
        <rect x="0" y="0" width="40" height="20" rx="4" fill="url(#diag)" />
        <circle cx="60" cy="20" r="12" fill="url(#glow)" stroke="currentColor" stroke-width="2" stroke-dasharray="4 2" />
        <ellipse cx="30" cy="60" rx="15" ry="8" fill="rgba(0, 255, 0, 0.5)" />
        <line x1="0" y1="80" x2="50" y2="80" stroke="navy" stroke-width="3" stroke-linecap="round" />
        <polyline points="60,60 70,75 80,60" fill="none" stroke="orange" stroke-linejoin="bevel" />
        <polygon points="85,80 95,95 75,95" fill="crimson" fill-rule="evenodd" />
        <path d="M 5 5 L 15 5 H 20 V 15 C 20 20 10 20 10 15 S 0 10 5 5 Q 8 2 12 5 T 18 5 A 5 5 0 0 1 25 10 Z" fill="currentColor" />
      </g>
      <g display="none">
        <rect x="0" y="0" width="100" height="100" fill="red" />
      </g>
      <g visibility="hidden">
        <rect x="0" y="0" width="10" height="10" fill="blue" />
        <circle cx="90" cy="10" r="5" fill="gold" visibility="visible" />
      </g>
    </svg>
    "##;

    let doc = SvgDocument::parse(markup).expect("valid SVG");
    assert_eq!(doc.size(), Size::new(64.0, 64.0));
    assert_eq!(doc.view_box(), Rect::new(0.0, 0.0, 100.0, 100.0));

    let accent = Color::rgb(0.1, 0.6, 0.9);
    let commands = doc.commands_in(Rect::new(0.0, 0.0, 128.0, 128.0), accent, 2.0, None);

    let mut paths = Vec::new();
    collect_paths(&commands, &mut paths);
    // Expected: rect fill, circle fill + stroke, ellipse fill, line stroke, polyline stroke,
    // polygon fill, path fill, visible circle inside hidden group = 9 path commands
    // (display="none" rect and hidden rect are skipped!).
    assert_eq!(paths.len(), 9, "got {} path commands", paths.len());
    assert!(
        paths
            .iter()
            .any(|p| matches!(p.fill, ShapeStyle::Linear(_))),
        "linear gradient resolved"
    );
    assert!(
        paths
            .iter()
            .any(|p| matches!(p.fill, ShapeStyle::Radial(_))),
        "radial gradient resolved"
    );
    assert!(
        paths
            .iter()
            .any(|p| p.fill == ShapeStyle::Color(accent.with_opacity(0.9))),
        "currentColor resolved with inherited fill-opacity"
    );
}

#[test]
fn svg_view_measures_naturally_resizes_clips_on_fill_and_uses_environment_foreground() {
    let icon =
        r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="currentColor"/></svg>"#;
    let accent = Color::rgb(0.9, 0.2, 0.3);

    let mut env = EnvironmentValues::new();
    env.set::<ForegroundKey>(accent);

    // Natural size comes from viewBox (24x24).
    let tree = TreeRef::new();
    let view = Svg::parse(icon).into_view();
    let mounted = Mount::new(&tree, &view, env.clone());
    let size = tree.size_that_fits(mounted.root(), ProposedSize::from(Size::new(100.0, 100.0)));
    assert_eq!(size, Size::new(24.0, 24.0));

    // Resizable + Fill clips to frame.
    let resizable = Svg::parse(icon)
        .resizable()
        .content_mode(ContentMode::Fill)
        .frame(100.0, 50.0);
    let cmds = paint_in(&resizable, ProposedSize::unspecified(), 1.0, env.clone());
    assert!(matches!(cmds.as_slice(), [Command::Clip(_)]));

    let mut paths = Vec::new();
    collect_paths(&cmds, &mut paths);
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].fill, ShapeStyle::Color(accent));

    // Image::svg convenience works too.
    let img_svg = Image::svg(icon).resizable().frame(48.0, 48.0);
    let img_cmds = paint_in(&img_svg, ProposedSize::unspecified(), 1.0, env);
    let mut img_paths = Vec::new();
    collect_paths(&img_cmds, &mut img_paths);
    assert_eq!(img_paths.len(), 1);
}

#[test]
fn svg_parser_enforces_untrusted_input_limits_and_never_panics() {
    // Oversized input (> 2 MiB) is rejected.
    let huge = format!("<svg>{}</svg>", " ".repeat(2 * 1024 * 1024 + 16));
    assert!(SvgDocument::parse(&huge).is_err());

    // Deep nesting (> 64) is rejected without stack overflow.
    let deep = format!("<svg>{}{}</svg>", "<g>".repeat(80), "</g>".repeat(80));
    assert!(SvgDocument::parse(&deep).is_err());

    // Too many elements (> 8192) is rejected.
    let many = format!("<svg>{}</svg>", "<rect width='1' height='1'/>".repeat(8200));
    assert!(SvgDocument::parse(&many).is_err());

    // Malformed, truncated, cyclic gradient href, DOCTYPE entity bomb, NaN/inf inputs never panic.
    let adversarial = [
        "",
        "not xml at all",
        "<svg",
        "<svg><rect></svg>",
        "<not-svg/>",
        r#"<!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;">]><svg viewBox="0 0 10 10"><rect width="5" height="5"/></svg>"#,
        r#"<svg viewBox="NaN inf -1 0"><rect width="NaN" height="inf" rx="1e30"/><path d="M NaN inf L 1e20 1e20"/></svg>"#,
        r##"<svg viewBox="0 0 10 10"><defs><linearGradient id="a" href="#b"/><linearGradient id="b" href="#a"/></defs><rect width="10" height="10" fill="url(#a)"/></svg>"##,
        r#"<svg viewBox="0 0 10 10"><g transform="rotate(NaN) scale(1e20) matrix(1,2)"><rect width="10" height="10"/></g></svg>"#,
    ];

    for input in adversarial {
        let parsed = SvgDocument::parse(input);
        if let Ok(doc) = parsed {
            let _ = doc.commands_in(Rect::new(0.0, 0.0, 20.0, 20.0), Color::BLACK, 1.0, None);
        }
    }

    // Invalid UTF-8 bytes return an error cleanly.
    assert!(SvgDocument::parse_bytes(&[0xFF, 0xFE, 0x00]).is_err());
}

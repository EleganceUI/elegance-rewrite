//! Filled paths: coverage, fill rules, anti-aliasing, large content, and fewer effects.

mod common;

use common::*;
use elg_geometry::{FillRule, Path, Point, Polyline, Rect, StrokeAlignment, StrokeStyle};
use elg_paint::{Color, LinearGradient, ShapeStyle, Stops, UnitPoint};
use elg_render::display::{Command, PathCommand};
use elg_render::gpu::{EffectsSetting, Renderer, Target};
use std::sync::Arc;

const BLACK_ON_WHITE: Color = Color::WHITE;

fn square(x: f32, y: f32, side: f32) -> [(f32, f32); 4] {
    [(x, y), (x + side, y), (x + side, y + side), (x, y + side)]
}

#[test]
fn a_triangle_fills_its_inside_and_nothing_else() {
    let Some(context) = context() else { return };
    let triangle = path(
        &[&[(0.0, 20.0), (10.0, 0.0), (20.0, 20.0)]],
        Rect::new(0.0, 0.0, 20.0, 20.0),
        Point::new(2.0, 2.0),
        Color::BLACK,
        FillRule::NonZero,
    );
    let frame = draw(&context, &scene(24, 24, BLACK_ON_WHITE, vec![triangle]));
    assert_eq!(frame.at(12, 18), [0, 0, 0, 255], "inside, near the base");
    assert_eq!(frame.at(12, 6), [0, 0, 0, 255], "inside, near the apex");
    assert_eq!(
        frame.at(3, 4),
        [255, 255, 255, 255],
        "outside, in the bounding box's corner"
    );
    assert_eq!(frame.at(22, 4), [255, 255, 255, 255]);
}

#[test]
fn the_fill_rule_decides_overlaps() {
    let Some(context) = context() else { return };
    // Two nested squares wound the same way: non-zero fills the middle, even-odd leaves a hole.
    let outer = square(0.0, 0.0, 30.0);
    let inner = square(10.0, 10.0, 10.0);
    let bounds = Rect::new(0.0, 0.0, 30.0, 30.0);
    for (rule, middle) in [(FillRule::NonZero, 0), (FillRule::EvenOdd, 255)] {
        let command = path(
            &[&outer, &inner],
            bounds,
            Point::default(),
            Color::BLACK,
            rule,
        );
        let frame = draw(&context, &scene(30, 30, Color::WHITE, vec![command]));
        assert_eq!(frame.at(15, 15)[0], middle, "{rule:?}");
        assert_eq!(frame.at(5, 5)[0], 0, "{rule:?}: the ring is filled");
    }
}

#[test]
fn a_path_edge_through_a_pixel_covers_it_in_proportion() {
    let Some(context) = context() else { return };
    // The edge at x = 2.5 splits pixel 2 into halves; half coverage of black over white is 0.5 linear.
    let command = path(
        &[&square(2.5, 0.0, 10.0)],
        Rect::new(2.5, 0.0, 10.0, 10.0),
        Point::default(),
        Color::BLACK,
        FillRule::NonZero,
    );
    let frame = draw(&context, &scene(14, 4, Color::WHITE, vec![command]));
    assert!(near(frame.at(2, 2)[0], 188, 6), "{:?}", frame.at(2, 2));
    assert_eq!(frame.at(5, 2)[0], 0);
    assert_eq!(frame.at(1, 2)[0], 255);
}

#[test]
fn with_fewer_effects_paths_are_not_multisampled() {
    let Some(context) = context_with(EffectsSetting::Fewer) else {
        return;
    };
    let command = path(
        &[&square(2.5, 0.0, 10.0)],
        Rect::new(2.5, 0.0, 10.0, 10.0),
        Point::default(),
        Color::BLACK,
        FillRule::NonZero,
    );
    let frame = draw(&context, &scene(14, 4, Color::WHITE, vec![command]));
    // One sample per pixel: the edge pixel is either in or out, never a blend.
    assert!(matches!(frame.at(2, 2)[0], 0 | 255), "{:?}", frame.at(2, 2));
}

#[test]
fn a_path_takes_a_gradient_through_its_mask() {
    let Some(context) = context() else { return };
    let gradient = ShapeStyle::Linear(LinearGradient {
        stops: Stops::evenly(&[Color::BLACK, Color::WHITE]),
        start: UnitPoint::LEADING,
        end: UnitPoint::TRAILING,
    });
    let command = path(
        &[&square(0.0, 0.0, 100.0)],
        Rect::new(0.0, 0.0, 100.0, 100.0),
        Point::default(),
        gradient,
        FillRule::NonZero,
    );
    let frame = draw(&context, &scene(100, 100, Color::BLACK, vec![command]));
    assert!(near(frame.at(49, 50)[0], 128, 4), "{:?}", frame.at(49, 50));
    assert!(frame.at(20, 50)[0] < frame.at(80, 50)[0]);
}

#[test]
fn content_far_taller_than_the_window_draws_its_visible_end() {
    let Some(context) = context() else { return };
    // A path 20000 tall, scrolled so its last 50 rows show at the top of a 100 by 100 window.
    let tall = [(0.0, 0.0), (100.0, 0.0), (100.0, 20000.0), (0.0, 20000.0)];
    let command = path(
        &[&tall],
        Rect::new(0.0, 0.0, 100.0, 20000.0),
        Point::new(0.0, -19950.0),
        Color::BLACK,
        FillRule::NonZero,
    );
    let frame = draw(&context, &scene(100, 100, Color::WHITE, vec![command]));
    assert_eq!(frame.at(50, 10), [0, 0, 0, 255]);
    assert_eq!(frame.at(50, 45), [0, 0, 0, 255]);
    assert_eq!(frame.at(50, 60), [255, 255, 255, 255]);
}

#[test]
fn an_unchanged_path_keeps_its_mask_between_frames() {
    let Some(context) = context() else { return };
    let command = path(
        &[&square(1.0, 1.0, 8.0)],
        Rect::new(1.0, 1.0, 8.0, 8.0),
        Point::default(),
        Color::BLACK,
        FillRule::NonZero,
    );
    let s = scene(10, 10, Color::WHITE, vec![command.clone(), command]);
    let target = Target::offscreen(&context, 10, 10);
    let mut renderer = Renderer::new();
    renderer.render(&context, &s, &target);
    assert_eq!(renderer.masks().len(), 1, "the same path is made once");
    renderer.render(&context, &s, &target);
    assert_eq!(renderer.masks().len(), 1, "and not again on the next frame");
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn a_shallow_diagonal_triangle_has_fine_anti_aliasing_levels() {
    let Some(context) = context() else { return };
    // A shallow 1:6 diagonal triangle edge crosses many pixels at distinct sub-pixel fractions.
    // 2x2 supersampled 4x MSAA (16x effective coverage) produces many more than 4x MSAA's 3
    // interior gray levels (5 total including 0 and 255).
    let triangle = path(
        &[&[(2.0, 22.0), (62.0, 12.0), (62.0, 22.0)]],
        Rect::new(2.0, 12.0, 60.0, 10.0),
        Point::default(),
        Color::WHITE,
        FillRule::NonZero,
    );
    let frame = draw(&context, &scene(64, 24, Color::BLACK, vec![triangle]));
    let mut interior_levels = std::collections::BTreeSet::new();
    for y in 11..23 {
        for x in 1..63 {
            let v = frame.at(x, y)[0];
            if v > 0 && v < 255 {
                interior_levels.insert(v);
            }
        }
    }
    assert!(
        interior_levels.len() >= 6,
        "expected fine supersampled AA levels along diagonal edge, got {:?}",
        interior_levels
    );
}

#[test]
fn identical_paths_with_distinct_arcs_share_one_cached_mask() {
    let Some(context) = context() else { return };
    // Immediate-mode Canvas rebuilds a fresh Arc<Vec<Polyline>> every frame for unchanged geometry;
    // content hashing must reuse the cached mask instead of allocating and rasterizing again.
    let make = || {
        path(
            &[&[(2.0, 22.0), (16.0, 2.0), (30.0, 22.0)]],
            Rect::new(2.0, 2.0, 28.0, 20.0),
            Point::default(),
            Color::BLACK,
            FillRule::NonZero,
        )
    };
    let target = Target::offscreen(&context, 34, 26);
    let mut renderer = Renderer::new();

    renderer.render(
        &context,
        &scene(34, 26, Color::WHITE, vec![make()]),
        &target,
    );
    let first = target.read_pixels(&context);
    assert_eq!(renderer.masks().len(), 1);

    renderer.render(
        &context,
        &scene(34, 26, Color::WHITE, vec![make()]),
        &target,
    );
    let second = target.read_pixels(&context);
    assert_eq!(
        renderer.masks().len(),
        1,
        "rebuilt Arc with identical geometry must hit the mask cache"
    );
    assert_eq!(first, second);
    assert_eq!(
        context.errors().count(),
        0,
        "{:?}",
        context.errors().first()
    );
}

#[test]
fn paint_bounds_anchors_a_gradient_to_the_full_shape_even_when_trimmed() {
    let Some(context) = context() else { return };
    // A horizontal black-to-white gradient over [0, 100] applied to a trimmed [0, 50] half-bar.
    let gradient = ShapeStyle::Linear(LinearGradient {
        stops: Stops::evenly(&[Color::BLACK, Color::WHITE]),
        start: UnitPoint::LEADING,
        end: UnitPoint::TRAILING,
    });
    let polygons = vec![Polyline {
        points: square(0.0, 20.0, 50.0)
            .into_iter()
            .map(|(x, y)| Point::new(x, y))
            .collect(),
        closed: true,
    }];
    let command = Command::Path(PathCommand {
        polygons: Arc::new(polygons),
        bounds: Rect::new(0.0, 20.0, 50.0, 50.0),
        paint_bounds: Some(Rect::new(0.0, 20.0, 100.0, 50.0)),
        scale: 1.0,
        offset: Point::default(),
        fill: gradient,
        rule: FillRule::NonZero,
    });
    let frame = draw(&context, &scene(100, 90, Color::BLACK, vec![command]));

    // At x = 49 (nearly the right edge of the trimmed half), the gradient is near 50% gray (~128),
    // not near white (255) as it would be without paint_bounds.
    assert!(near(frame.at(49, 45)[0], 128, 6), "{:?}", frame.at(49, 45));
    assert!(near(frame.at(25, 45)[0], 64, 6), "{:?}", frame.at(25, 45));
}

#[test]
fn stroked_paths_render_gradients_dashes_dots_and_aligned_strokes() {
    let Some(context) = context() else { return };
    let path_cmd = |p: &Path, fill: ShapeStyle| {
        let polygons: Vec<Polyline> = p
            .flatten(0.1)
            .into_iter()
            .filter(|line| line.points.len() >= 3)
            .map(|mut line| {
                line.closed = true;
                line
            })
            .collect();
        Command::Path(PathCommand {
            polygons: Arc::new(polygons),
            bounds: p.bounds(),
            paint_bounds: None,
            scale: 1.0,
            offset: Point::default(),
            fill,
            rule: FillRule::NonZero,
        })
    };

    // Dashed gradient line across the top.
    let mut line = Path::new();
    line.move_to(Point::new(10.0, 20.0))
        .line_to(Point::new(90.0, 20.0));
    let dashed_stroke = line.stroked(&StrokeStyle::dashed(6.0, 20.0, 20.0), 0.1);
    let gradient = ShapeStyle::Linear(LinearGradient {
        stops: Stops::evenly(&[Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0)]),
        start: UnitPoint::LEADING,
        end: UnitPoint::TRAILING,
    });
    let frame = draw(
        &context,
        &scene(
            100,
            40,
            Color::BLACK,
            vec![path_cmd(&dashed_stroke, gradient)],
        ),
    );
    // First dash (x=10..30) is red-dominant, gap (x=30..50) is black, second dash (x=50..70) is purple/blue.
    assert!(
        frame.at(15, 20)[0] > 200 && frame.at(15, 20)[2] < 60,
        "{:?}",
        frame.at(15, 20)
    );
    assert_eq!(frame.at(40, 20), [0, 0, 0, 255]);
    assert!(frame.at(65, 20)[2] > 140, "{:?}", frame.at(65, 20));

    // Outside-aligned square stroke leaves the square interior untouched.
    let mut box_path = Path::new();
    box_path.add_rect(Rect::new(20.0, 20.0, 40.0, 40.0));
    let outside = box_path.stroked(
        &StrokeStyle::solid(6.0).alignment(StrokeAlignment::Outside),
        0.1,
    );
    let frame = draw(
        &context,
        &scene(
            80,
            80,
            Color::BLACK,
            vec![path_cmd(&outside, ShapeStyle::Color(Color::WHITE))],
        ),
    );
    assert_eq!(frame.at(17, 40), [255, 255, 255, 255], "on outside stroke");
    assert_eq!(frame.at(23, 40), [0, 0, 0, 255], "inside box stays clear");
}

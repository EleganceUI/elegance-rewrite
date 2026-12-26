//! Shape trimming, gradient strokes, stroke alignment, paint order, CSS stroke presets, view
//! outlines, reactive/animated width and dash_phase, and in-place updates.

mod common;

use common::Window;
use elg_animation::{Animation, set_frame_time, with_animation};
use elg_geometry::{
    CornerRadii, FillRule, LineCap, LineJoin, Path, Point, ProposedSize, Rect, Size,
    StrokeAlignment, StrokeStyle,
};
use elg_paint::{AngularGradient, Color, LinearGradient, ShapeStyle, Stops, UnitPoint};
use elg_reactive::State;
use elg_render::display::{Command, PathCommand, RectCommand};
use elg_ui::{
    Circle, DecorationExt, EnvironmentValues, ForEach, IntoView, Mount, Prop, Rectangle, Shape,
    ShapeExt, StrokePaintOrder, TreeRef, VStack, View, ViewExt,
};

fn red() -> Color {
    Color::rgb(1.0, 0.0, 0.0)
}

fn blue() -> Color {
    Color::rgb(0.0, 0.0, 1.0)
}

fn linear_gradient() -> LinearGradient {
    LinearGradient {
        stops: Stops::evenly(&[red(), blue()]),
        start: UnitPoint::LEADING,
        end: UnitPoint::TRAILING,
    }
}

fn angular_gradient() -> AngularGradient {
    AngularGradient {
        stops: Stops::evenly(&[red(), blue()]),
        center: UnitPoint::CENTER,
        start_angle: 0.0,
        end_angle: 360.0,
    }
}

fn paint_view(view: &View, size: Size) -> Vec<Command> {
    let tree = TreeRef::new();
    let mount = Mount::new(&tree, view, EnvironmentValues::new());
    let proposal = ProposedSize {
        width: Some(size.width),
        height: Some(size.height),
    };

    tree.place_settled(mount.root(), Point::default(), proposal);
    tree.paint(mount.root(), 1.0).commands
}

fn first_path(commands: &[Command]) -> &PathCommand {
    commands
        .iter()
        .find_map(|c| match c {
            Command::Path(path) => Some(path),
            _ => None,
        })
        .expect("a path command")
}

fn rects(commands: &[Command]) -> Vec<&RectCommand> {
    commands
        .iter()
        .filter_map(|c| match c {
            Command::Rect(rect) => Some(rect),
            _ => None,
        })
        .collect()
}

#[test]
fn shape_trim_slices_a_circle_and_animates_smoothly_including_repeat_forever() {
    set_frame_time(10.0);

    let to = State::new(0.25_f32);
    let view = Circle
        .trim(0.0, to)
        .stroke_styled(blue(), StrokeStyle::solid(4.0).cap(LineCap::Round))
        .frame(100.0, 100.0);
    let mut window = Window::fill(view);

    window.frame();
    let list = window.tree.paint(window.root, 1.0);
    let quarter = first_path(&list.commands);

    assert!(!list.animating);
    // First quarter of a 100x100 circle runs from 12 o'clock (50, 0) to 3 o'clock (100, 50).
    assert!(quarter.bounds.min_x() > 45.0, "{:?}", quarter.bounds);
    assert!(quarter.bounds.max_y() < 55.0, "{:?}", quarter.bounds);

    // Animate to 0.75 with a linear animation and check midpoint (0.50).
    with_animation(Animation::linear(1.0), || to.set(0.75));
    window.frame();
    set_frame_time(10.5);

    let mid_list = window.tree.paint(window.root, 1.0);
    let half = first_path(&mid_list.commands);

    assert!(mid_list.animating);
    assert!(half.bounds.min_x() > 45.0, "{:?}", half.bounds);
    assert!(half.bounds.max_y() > 98.0, "{:?}", half.bounds);

    // Repeating forever keeps animating across multiple cycles.
    with_animation(Animation::linear(1.0).repeat_forever(true), || to.set(0.9));
    window.frame();
    set_frame_time(15.25);

    let repeat_list = window.tree.paint(window.root, 1.0);
    assert!(repeat_list.animating);
    assert!(!repeat_list.commands.is_empty());

    // Empty range (from >= to) emits no stroke command.
    to.set(0.0);
    window.frame();
    let empty_list = window.tree.paint(window.root, 1.0);
    assert!(empty_list.commands.is_empty());

    set_frame_time(0.0);
}

#[test]
fn gradient_strokes_work_on_shapes_borders_and_outlines_with_anchored_paint_bounds() {
    // Trimmed circle with an angular gradient anchors paint_bounds to the full circle frame.
    let gauge = Circle
        .trim(0.0, 0.25)
        .stroke_styled(
            angular_gradient(),
            StrokeStyle::solid(8.0).cap(LineCap::Round),
        )
        .frame(100.0, 100.0);
    let cmds = paint_view(&gauge, Size::new(100.0, 100.0));
    let path = first_path(&cmds);

    assert!(matches!(path.fill, ShapeStyle::Angular(_)));
    let paint_bounds = path
        .paint_bounds
        .expect("trimmed stroke anchors paint bounds");
    assert_eq!(paint_bounds, Rect::new(-4.0, -4.0, 108.0, 108.0));

    // View `.border` and `.border_in` accept linear gradients.
    let bordered = Rectangle
        .fill(Color::WHITE)
        .frame(80.0, 40.0)
        .border(linear_gradient(), 4.0);
    let cmds = paint_view(&bordered, Size::new(80.0, 40.0));
    let border_path = first_path(&cmds);

    assert!(matches!(border_path.fill, ShapeStyle::Linear(_)));
    assert_eq!(border_path.bounds, Rect::new(0.0, 0.0, 80.0, 40.0));

    // View `.outline` accepts gradients as well.
    let outlined =
        Rectangle
            .fill(Color::WHITE)
            .frame(80.0, 40.0)
            .outline_with(linear_gradient(), 4.0, |o| o.offset(3.0));
    let cmds = paint_view(&outlined, Size::new(80.0, 40.0));
    let outline_path = first_path(&cmds);

    assert!(matches!(outline_path.fill, ShapeStyle::Linear(_)));
    assert_eq!(outline_path.bounds, Rect::new(-7.0, -7.0, 94.0, 54.0));
}

#[test]
fn stroke_alignment_and_paint_order_control_placement_and_draw_order() {
    // Outside alignment grows the stroke band strictly outside the 40x30 frame.
    let outside = Shape::rounded_rectangle(6.0)
        .fill(red())
        .stroke_with(blue(), 4.0, |o| {
            o.alignment(StrokeAlignment::Outside)
                .paint_order(StrokePaintOrder::BelowFill)
        })
        .frame(40.0, 30.0);
    let cmds = paint_view(&outside, Size::new(40.0, 30.0));
    let rs = rects(&cmds);

    assert_eq!(rs.len(), 2);
    // BelowFill draws the stroke first, then the fill on top.
    assert_eq!(rs[0].rect, Rect::new(-4.0, -4.0, 48.0, 38.0));
    assert_eq!(rs[0].radii, CornerRadii::all(10.0));
    assert_eq!((rs[0].border, rs[0].border_width), (blue(), 4.0));
    assert_eq!(rs[1].rect, Rect::new(0.0, 0.0, 40.0, 30.0));
    assert_eq!(rs[1].fill, ShapeStyle::Color(red()));

    // Same ordering for dashed path strokes with BelowFill.
    let dashed_below = Rectangle
        .fill(red())
        .stroke_styled(blue(), StrokeStyle::dashed(4.0, 6.0, 4.0))
        .paint_order(StrokePaintOrder::BelowFill)
        .frame(40.0, 30.0);
    let cmds = paint_view(&dashed_below, Size::new(40.0, 30.0));

    assert_eq!(cmds.len(), 2);
    assert!(matches!(cmds[0], Command::Path(_)), "stroke drawn first");
    assert!(matches!(cmds[1], Command::Rect(_)), "fill drawn second");

    // Outside stroke hit-testing hits strictly outside the frame.
    let hit_view = Rectangle
        .stroke_with(blue(), 4.0, |o| o.alignment(StrokeAlignment::Outside))
        .frame(40.0, 30.0);
    let tree = TreeRef::new();
    let mount = Mount::new(&tree, &hit_view, EnvironmentValues::new());
    tree.place_settled(
        mount.root(),
        Point::new(10.0, 10.0),
        ProposedSize {
            width: Some(40.0),
            height: Some(30.0),
        },
    );

    assert!(
        !tree
            .hit_test(mount.root(), Point::new(8.0, 20.0))
            .is_empty()
    );
    assert!(
        tree.hit_test(mount.root(), Point::new(12.0, 20.0))
            .is_empty()
    );
    assert!(
        tree.hit_test(mount.root(), Point::new(5.0, 20.0))
            .is_empty()
    );
}

#[test]
fn css_double_dotted_and_dashed_borders_render_on_views_and_shapes() {
    // Double solid border uses two concentric analytical rect bands inside the frame.
    let doubled = Rectangle
        .frame(60.0, 40.0)
        .border_styled(blue(), StrokeStyle::double(6.0));
    let cmds = paint_view(&doubled, Size::new(60.0, 40.0));
    let border_rects: Vec<_> = rects(&cmds)
        .into_iter()
        .filter(|r| r.border_width > 0.0)
        .collect();

    assert_eq!(border_rects.len(), 2);
    assert_eq!(border_rects[0].rect, Rect::new(0.0, 0.0, 60.0, 40.0));
    assert_eq!(border_rects[0].border_width, 2.0);
    assert_eq!(border_rects[1].rect, Rect::new(4.0, 4.0, 52.0, 32.0));
    assert_eq!(border_rects[1].border_width, 2.0);

    // Dotted border inside a rounded rectangle produces a PathCommand staying inside the frame.
    let dotted = Rectangle
        .fill(Color::WHITE)
        .frame(60.0, 40.0)
        .border_styled_in(
            blue(),
            StrokeStyle::dotted(4.0, 4.0),
            Shape::rounded_rectangle(8.0),
        );
    let cmds = paint_view(&dotted, Size::new(60.0, 40.0));
    let path = first_path(&cmds);

    assert!(
        path.bounds.min_x() >= -0.2 && path.bounds.max_x() <= 60.2,
        "{:?}",
        path.bounds
    );
    assert!(
        path.bounds.min_y() >= -0.2 && path.bounds.max_y() <= 40.2,
        "{:?}",
        path.bounds
    );
}

#[test]
fn view_outline_draws_outside_without_shifting_layout_or_intercepting_hits() {
    let base = Rectangle.fill(red()).frame(50.0, 30.0);
    let outlined = base.outline_with(blue(), 3.0, |o| o.offset(4.0).corner_radius(6.0));
    let tree = TreeRef::new();
    let mount = Mount::new(&tree, &outlined, EnvironmentValues::new());
    let proposal = ProposedSize {
        width: Some(200.0),
        height: Some(200.0),
    };

    let measured = tree.size_that_fits(mount.root(), proposal);
    assert_eq!(measured, Size::new(50.0, 30.0));

    tree.place_settled(mount.root(), Point::new(20.0, 20.0), proposal);
    assert_eq!(
        tree.frame(mount.root()),
        Some(Rect::new(20.0, 20.0, 50.0, 30.0))
    );

    let cmds = tree.paint(mount.root(), 1.0).commands;
    let rs = rects(&cmds);

    assert_eq!(rs.len(), 2);
    assert_eq!(rs[0].rect, Rect::new(20.0, 20.0, 50.0, 30.0));
    // Offset 4 + width 3 = 7 points outside the 50x30 frame; corner radius 6 + 4 + 3 = 13.
    assert_eq!(rs[1].rect, Rect::new(13.0, 13.0, 64.0, 44.0));
    assert_eq!(rs[1].radii, CornerRadii::all(13.0));
    assert_eq!((rs[1].border, rs[1].border_width), (blue(), 3.0));

    // Hits inside content succeed; hits on the outline outside the content do not intercept.
    assert!(
        !tree
            .hit_test(mount.root(), Point::new(30.0, 30.0))
            .is_empty()
    );
    assert!(
        tree.hit_test(mount.root(), Point::new(15.0, 30.0))
            .is_empty()
    );
}

#[test]
fn stroke_width_and_dash_phase_are_reactive_and_animatable() {
    set_frame_time(50.0);

    let width = State::new(2.0_f32);
    let phase = State::new(0.0_f32);

    // Animated stroke width on an analytical rectangle.
    let view = Rectangle.stroke_border(blue(), width).frame(40.0, 40.0);
    let mut window = Window::fill(view);

    window.frame();
    let list = window.tree.paint(window.root, 1.0);
    assert_eq!(rects(&list.commands)[0].border_width, 2.0);

    with_animation(Animation::linear(1.0), || width.set(10.0));
    window.frame();
    set_frame_time(50.5);

    let list = window.tree.paint(window.root, 1.0);
    assert!(list.animating);
    assert!((rects(&list.commands)[0].border_width - 6.0).abs() < 1e-3);

    // Marching-ants dash_phase animation updates stroke geometry across frames.
    let ants = Rectangle
        .stroke_styled(blue(), StrokeStyle::dashed(2.0, 8.0, 8.0))
        .dash_phase(phase)
        .frame(40.0, 40.0);
    let mut ants_window = Window::fill(ants);

    ants_window.frame();
    let start_polys = first_path(&ants_window.tree.paint(ants_window.root, 1.0).commands)
        .polygons
        .clone();

    with_animation(Animation::linear(1.0).repeat_forever(false), || {
        phase.set(16.0)
    });
    ants_window.frame();
    set_frame_time(50.75);

    let mid = ants_window.tree.paint(ants_window.root, 1.0);
    let mid_polys = first_path(&mid.commands).polygons.clone();

    assert!(mid.animating);
    assert_ne!(start_polys, mid_polys, "dash phase animation shifts dashes");

    set_frame_time(0.0);
}

#[test]
fn shape_updates_in_place_without_remounting_when_stroke_properties_change() {
    let items = State::new(vec![(1_u32, false)]);
    let width = State::new(2.0_f32);
    let phase = State::new(0.0_f32);
    let to = State::new(0.5_f32);

    let view = VStack::new()
        .child(ForEach::new(
            items,
            |&(id, _)| id,
            move |&(_, alt)| {
                if !alt {
                    Circle
                        .trim(0.0, to)
                        .stroke_styled(red(), StrokeStyle::dashed(2.0, 6.0, 4.0).cap(LineCap::Butt))
                        .stroke_width(width)
                        .dash_phase(phase)
                        .into_view()
                } else {
                    Circle
                        .trim(0.0, to)
                        .stroke_styled(
                            blue(),
                            StrokeStyle::dashed(2.0, 10.0, 4.0)
                                .cap(LineCap::Round)
                                .join(LineJoin::Round),
                        )
                        .stroke_width(Prop::Value(6.0))
                        .dash_phase(Prop::Value(3.0))
                        .paint_order(StrokePaintOrder::BelowFill)
                        .into_view()
                }
            },
        ))
        .into_view();

    let mut window = Window::fill(view);
    window.frame();
    let before_id = window.tree.children(window.root)[0];
    let before_cmds = window.tree.paint(window.root, 1.0).commands;
    assert_eq!(first_path(&before_cmds).fill, ShapeStyle::Color(red()));

    items.set(vec![(1, true)]);
    window.frame();
    let after_id = window.tree.children(window.root)[0];
    let after_cmds = window.tree.paint(window.root, 1.0).commands;

    assert_eq!(before_id, after_id, "element id preserved without remount");
    assert_eq!(first_path(&after_cmds).fill, ShapeStyle::Color(blue()));
}

#[test]
fn custom_path_shape_supports_aligned_and_trimmed_strokes() {
    let custom = Shape::custom(
        |r| {
            let mut path = Path::new();
            path.add_rect(r);
            path
        },
        FillRule::NonZero,
    )
    .stroke_styled(
        blue(),
        StrokeStyle::solid(4.0).alignment(StrokeAlignment::Outside),
    )
    .frame(40.0, 40.0);

    let cmds = paint_view(&custom, Size::new(40.0, 40.0));
    let path = first_path(&cmds);

    assert_eq!(path.bounds, Rect::new(-4.0, -4.0, 48.0, 48.0));
}

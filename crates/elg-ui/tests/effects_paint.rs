//! What blur, colour filters, blend modes, rotation and scale make of what a view draws. No C++
//! test pins these at the view level, so the display lists are traced by hand from the C++
//! painting code.

use elg_geometry::{FillRule, Path, Point, ProposedSize, Rect};
use elg_paint::{BlendMode, Color, ColorMatrix, Shadow, ShapeStyle, UnitPoint};
use elg_reactive::{State, flush_effects};
use elg_render::display::{Command, Layer};
use elg_ui::{
    AnchorOptions, ColorFilter, EffectsExt, EnvironmentValues, IntoProp, Mount, Rectangle, Shape,
    ShapeExt, TreeRef, View, ViewExt,
};

fn red() -> Color {
    Color::new(0.8, 0.4, 0.2, 1.0)
}

fn style(color: Color) -> ShapeStyle {
    ShapeStyle::Color(color)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

/// A rectangle of 40 by 20 at the origin, which is one filled shape.
fn square() -> View {
    Rectangle.fill(red()).frame(40.0, 20.0)
}

/// A triangle in 40 by 20: a path, which is never one filled shape.
fn triangle() -> View {
    Shape::custom(
        |r| {
            let mut path = Path::new();

            path.move_to(Point::new(r.x + r.width / 2.0, r.y))
                .line_to(Point::new(r.max_x(), r.max_y()))
                .line_to(Point::new(r.x, r.max_y()))
                .close();

            path
        },
        FillRule::NonZero,
    )
    .fill(red())
    .frame(40.0, 20.0)
}

fn paint(view: &View) -> Vec<Command> {
    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, view, EnvironmentValues::new());

    tree.size_that_fits(mounted.root(), ProposedSize::unspecified());
    tree.place(
        mounted.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );

    tree.paint(mounted.root(), 1.0).commands
}

fn only_layer(commands: &[Command]) -> &Layer {
    assert_eq!(commands.len(), 1, "{commands:?}");

    match &commands[0] {
        Command::Layer(layer) => layer,
        other => panic!("not a layer: {other:?}"),
    }
}

fn rect_of(command: &Command) -> &elg_render::display::RectCommand {
    match command {
        Command::Rect(rect) => rect,
        other => panic!("not a rectangle: {other:?}"),
    }
}

#[test]
fn a_blur_makes_a_layer_of_what_is_drawn_with_the_radius_and_whether_its_edges_stay_sharp() {
    let commands = paint(&square().blur(4.0));
    let layer = only_layer(&commands);

    assert_eq!(layer.blur, 4.0);
    assert!(!layer.blur_opaque);
    assert_eq!(layer.bounds, Rect::new(0.0, 0.0, 40.0, 20.0));
    assert_eq!(layer.opacity, 1.0);
    assert_eq!(layer.blend, BlendMode::Normal);
    assert!(layer.transform.is_none() && layer.color_matrix.is_none());
    assert_eq!(layer.children.len(), 1);

    let commands = paint(&square().blur_with(4.0, |options| options.opaque(true)));

    assert!(only_layer(&commands).blur_opaque);
}

#[test]
fn a_blur_of_nothing_or_less_makes_no_layer() {
    for radius in [0.0, -3.0, f32::NAN] {
        let commands = paint(&square().blur(radius));

        assert_eq!(commands.len(), 1);
        assert_eq!(rect_of(&commands[0]).rect, Rect::new(0.0, 0.0, 40.0, 20.0));
    }
}

#[test]
fn a_colour_filter_on_one_filled_shape_changes_its_colours_and_makes_no_layer() {
    let commands = paint(&square().brightness(0.1));
    let shape = rect_of(&commands[0]);

    assert_eq!(commands.len(), 1);
    assert_eq!(shape.fill, style(ColorMatrix::brightness(0.1).apply(red())));
}

#[test]
fn a_colour_filter_changes_the_border_the_shadows_and_the_stops_of_a_gradient() {
    let shadow = Shadow {
        color: Color::new(0.0, 0.0, 0.0, 0.5),
        radius: 4.0,
        x: 0.0,
        y: 2.0,
        spread: 0.0,
    };
    let commands = paint(&square().shadow(shadow).brightness(0.5));
    let matrix = ColorMatrix::brightness(0.5);

    // The filter is outside the shadow, so it filters it too.
    let Command::BoxShadow(box_shadow) = &commands[0] else {
        panic!("a shadow first: {commands:?}");
    };

    assert_eq!(box_shadow.color, matrix.apply(shadow.color));
    assert_eq!(rect_of(&commands[1]).fill, style(matrix.apply(red())));

    let gradient = ShapeStyle::Linear(elg_paint::LinearGradient::new(
        elg_paint::Stops(vec![
            elg_paint::GradientStop::new(red(), 0.0),
            elg_paint::GradientStop::new(Color::new(0.1, 0.2, 0.3, 1.0), 1.0),
        ]),
        UnitPoint::LEADING,
        UnitPoint::TRAILING,
    ));
    let commands = paint(&Rectangle.fill(gradient).frame(40.0, 20.0).grayscale(1.0));
    let ShapeStyle::Linear(filtered) = &rect_of(&commands[0]).fill else {
        panic!("a gradient");
    };
    let gray = ColorMatrix::grayscale(1.0);

    assert_eq!(filtered.stops.0[0].color, gray.apply(red()));
    assert_eq!(
        filtered.stops.0[1].color,
        gray.apply(Color::new(0.1, 0.2, 0.3, 1.0))
    );
    assert_eq!(filtered.stops.0[1].location, 1.0);
}

#[test]
fn a_colour_filter_on_anything_else_filters_a_layer() {
    for (view, matrix) in [
        (triangle().contrast(1.5), ColorMatrix::contrast(1.5)),
        (triangle().saturation(0.5), ColorMatrix::saturation(0.5)),
        (
            triangle().hue_rotation(90.0),
            ColorMatrix::hue_rotation(90.0),
        ),
        (triangle().sepia(0.7), ColorMatrix::sepia(0.7)),
        (triangle().color_invert(), ColorMatrix::invert(1.0)),
        (
            triangle().color_invert_amount(0.25),
            ColorMatrix::invert(0.25),
        ),
        (
            triangle().color_multiply(Color::new(0.5, 1.0, 1.0, 0.5)),
            ColorMatrix::multiply(Color::new(0.5, 1.0, 1.0, 0.5)),
        ),
        (
            triangle().luminance_to_alpha(),
            ColorMatrix::luminance_to_alpha(),
        ),
    ] {
        let commands = paint(&view);
        let layer = only_layer(&commands);

        assert_eq!(layer.color_matrix, Some(matrix));
        assert!(matches!(layer.children[0], Command::Path(_)));
    }
}

#[test]
fn a_filter_that_cannot_be_made_on_colours_filters_a_layer() {
    let backdrop = ShapeStyle::Backdrop(elg_paint::BackdropFill {
        blur: 8.0,
        ..elg_paint::BackdropFill::default()
    });
    let commands = paint(&Rectangle.fill(backdrop).frame(40.0, 20.0).brightness(0.2));

    assert_eq!(
        only_layer(&commands).color_matrix,
        Some(ColorMatrix::brightness(0.2))
    );
}

#[test]
fn filters_and_blurs_stack_one_layer_around_the_next_and_matrices_are_not_combined() {
    let commands = paint(&triangle().blur(2.0).brightness(0.1).contrast(2.0));
    let outer = only_layer(&commands);

    assert_eq!(outer.color_matrix, Some(ColorMatrix::contrast(2.0)));

    let Command::Layer(middle) = &outer.children[0] else {
        panic!("a layer inside: {outer:?}");
    };

    assert_eq!(middle.color_matrix, Some(ColorMatrix::brightness(0.1)));

    let Command::Layer(inner) = &middle.children[0] else {
        panic!("a layer inside that: {middle:?}");
    };

    assert_eq!(inner.blur, 2.0);
    assert!(inner.color_matrix.is_none());
}

#[test]
fn filters_on_one_filled_shape_go_on_one_after_the_other() {
    let commands = paint(&square().brightness(0.1).contrast(2.0));

    assert_eq!(commands.len(), 1);
    assert_eq!(
        rect_of(&commands[0]).fill,
        style(ColorMatrix::contrast(2.0).apply(ColorMatrix::brightness(0.1).apply(red())))
    );
}

#[test]
fn a_filter_and_opacity_fade_the_filtered_colour() {
    let commands = paint(&square().brightness(0.1).opacity(0.5));

    assert_eq!(
        rect_of(&commands[0]).fill,
        style(ColorMatrix::brightness(0.1).apply(red()).with_opacity(0.5))
    );
}

#[test]
fn a_blend_mode_makes_a_layer_even_for_one_filled_shape_and_normal_makes_none() {
    let commands = paint(&square().blend_mode(BlendMode::Multiply));
    let layer = only_layer(&commands);

    assert_eq!(layer.blend, BlendMode::Multiply);
    assert_eq!(layer.opacity, 1.0);

    let commands = paint(&square().blend_mode(BlendMode::Normal));

    assert!(matches!(commands[0], Command::Rect(_)));
}

#[test]
fn blend_modes_nested_make_a_layer_each() {
    let commands = paint(
        &square()
            .blend_mode(BlendMode::Screen)
            .blend_mode(BlendMode::Overlay),
    );
    let outer = only_layer(&commands);

    assert_eq!(outer.blend, BlendMode::Overlay);

    let Command::Layer(inner) = &outer.children[0] else {
        panic!("a layer inside");
    };

    assert_eq!(inner.blend, BlendMode::Screen);
}

#[test]
fn a_compositing_group_draws_what_is_inside_as_one_layer_of_its_own() {
    let commands = paint(&square().compositing_group());
    let layer = only_layer(&commands);

    assert_eq!(layer.blend, BlendMode::Normal);
    assert_eq!(layer.blur, 0.0);
    assert_eq!(layer.children.len(), 1);
}

#[test]
fn a_view_that_draws_nothing_draws_no_layer() {
    let empty = View::empty();

    for view in [
        empty.clone().blur(4.0),
        empty.clone().blend_mode(BlendMode::Multiply),
        empty.clone().compositing_group(),
        empty.rotation_effect(30.0),
    ] {
        assert!(paint(&view).is_empty());
    }
}

#[test]
fn a_rotation_is_a_layer_turning_about_the_centre_clockwise() {
    let commands = paint(&triangle().rotation_effect(90.0));
    let transform = only_layer(&commands).transform.expect("a transform");

    // On screen y points down, so a positive angle turns clockwise.
    assert!(near(transform.a, 0.0) && near(transform.b, 1.0));
    assert!(near(transform.c, -1.0) && near(transform.d, 0.0));
    assert_eq!(transform.pivot, Point::new(20.0, 10.0));
}

#[test]
fn a_rotation_makes_a_layer_even_for_one_filled_shape() {
    let commands = paint(&square().rotation_effect(45.0));

    assert!(only_layer(&commands).transform.is_some());
}

#[test]
fn a_rotation_of_nothing_makes_no_layer_and_a_number_that_is_not_one_counts_as_nothing() {
    for degrees in [0.0, f32::NAN, f32::INFINITY] {
        let commands = paint(&square().rotation_effect(degrees));

        assert!(matches!(commands[0], Command::Rect(_)), "{degrees}");
    }
}

#[test]
fn the_anchor_is_where_the_view_turns_in_unit_coordinates_of_its_frame() {
    let commands = paint(
        &triangle().rotation_effect_with(30.0, |options| options.anchor(UnitPoint::new(0.0, 1.0))),
    );

    assert_eq!(
        only_layer(&commands).transform.expect("a transform").pivot,
        Point::new(0.0, 20.0)
    );
}

#[test]
fn the_anchor_moves_with_the_offset_that_is_outside_the_rotation_and_not_with_one_inside() {
    // Offset outside: the whole layer is moved, pivot with it.
    let commands = paint(&triangle().rotation_effect(90.0).offset(10.0, 5.0));
    let layer = only_layer(&commands);

    assert_eq!(layer.bounds, Rect::new(10.0, 5.0, 40.0, 20.0));
    assert_eq!(
        layer.transform.expect("a transform").pivot,
        Point::new(30.0, 15.0)
    );

    // Offset inside: the content moves, and the view still turns about where its frame is.
    let commands = paint(&triangle().offset(10.0, 5.0).rotation_effect(90.0));
    let layer = only_layer(&commands);

    assert_eq!(layer.bounds, Rect::new(10.0, 5.0, 40.0, 20.0));
    assert_eq!(
        layer.transform.expect("a transform").pivot,
        Point::new(20.0, 10.0)
    );
}

#[test]
fn a_uniform_scale_scales_what_is_drawn_about_the_anchor_and_makes_no_layer() {
    let commands = paint(&square().scale_effect(2.0));

    assert_eq!(commands.len(), 1, "{commands:?}");
    // About the centre, (20, 10): twice as big around it.
    assert_eq!(
        rect_of(&commands[0]).rect,
        Rect::new(-20.0, -10.0, 80.0, 40.0)
    );

    let top_leading =
        paint(&square().scale_effect_with(0.5, |options| options.anchor(UnitPoint::new(0.0, 0.0))));

    assert_eq!(
        rect_of(&top_leading[0]).rect,
        Rect::new(0.0, 0.0, 20.0, 10.0)
    );
}

#[test]
fn a_uniform_scale_scales_paths_radii_borders_and_nested_layers() {
    let shadow = Shadow {
        color: Color::BLACK,
        radius: 6.0,
        x: 2.0,
        y: 4.0,
        spread: 1.0,
    };
    let commands = paint(&triangle().shadow(shadow).blur(3.0).scale_effect(2.0));
    let layer = only_layer(&commands);

    assert_eq!(layer.blur, 6.0);
    // What the scaled shape and its shadow reach.
    let drawn = Rect::new(-20.0, -10.0, 80.0, 40.0);

    assert_eq!(layer.bounds.union(drawn), layer.bounds);

    let Command::Layer(inner) = &layer.children[0] else {
        panic!("the shadow's layer inside");
    };
    let scaled = inner.shadow.expect("a shadow");

    assert_eq!(
        (scaled.radius, scaled.x, scaled.y, scaled.spread),
        (12.0, 4.0, 8.0, 2.0)
    );

    let plain = paint(&triangle());
    let big = paint(&triangle().scale_effect(2.0));
    let (Command::Path(was), Command::Path(now)) = (&plain[0], &big[0]) else {
        panic!("paths");
    };

    assert_eq!(now.scale, was.scale * 2.0);
    assert_eq!(
        now.offset,
        Point::new(
            20.0 + (was.offset.x - 20.0) * 2.0,
            10.0 + (was.offset.y - 10.0) * 2.0
        )
    );
}

#[test]
fn a_rounded_rectangle_scales_its_radii_and_border() {
    let view = Shape::rounded_rectangle(4.0)
        .stroke_border(Color::BLACK, 2.0)
        .frame(40.0, 20.0)
        .scale_effect(3.0);
    let commands = paint(&view);
    let shape = rect_of(&commands[0]);

    assert_eq!(shape.radii.top_left, 12.0);
    assert_eq!(shape.border_width, 6.0);
}

#[test]
fn a_scale_of_nothing_draws_nothing_and_one_that_is_not_a_number_counts_as_one() {
    assert!(paint(&square().scale_effect(0.0)).is_empty());

    assert!(paint(&square().scale_effect_xy(2.0, 0.0)).is_empty());

    let commands = paint(&square().scale_effect(f32::NAN));

    assert_eq!(rect_of(&commands[0]).rect, Rect::new(0.0, 0.0, 40.0, 20.0));
}

#[test]
fn an_uneven_scale_and_a_negative_one_are_a_layer_with_the_matrix() {
    let commands = paint(&square().scale_effect_xy(2.0, 0.5));
    let transform = only_layer(&commands).transform.expect("a transform");

    assert_eq!((transform.a, transform.d), (2.0, 0.5));
    assert_eq!(transform.pivot, Point::new(20.0, 10.0));

    let commands = paint(&square().scale_effect(-1.0));
    let transform = only_layer(&commands).transform.expect("a transform");

    assert_eq!((transform.a, transform.d), (-1.0, -1.0));
}

#[test]
fn a_scale_with_a_rotation_goes_in_a_layer_too() {
    let commands = paint(&square().scale_effect(2.0).rotation_effect(90.0));
    let outer = only_layer(&commands);

    assert!(near(outer.transform.expect("a transform").b, 1.0));
    // What is inside it was scaled where it is: no layer of its own.
    assert!(matches!(outer.children[0], Command::Rect(_)));
}

#[test]
fn what_follows_state_is_painted_as_it_is_and_only_a_different_value_asks_for_a_frame() {
    let tree = TreeRef::new();
    let degrees = State::new(0.0_f32);
    let radius = State::new(0.0_f32);
    let amount = State::new(0.0_f32);
    let view = triangle()
        .rotation_effect(degrees)
        .blur(radius)
        .brightness(amount);
    let mounted = Mount::new(&tree, &view, EnvironmentValues::new());
    let paint_now = || {
        tree.size_that_fits(mounted.root(), ProposedSize::unspecified());
        tree.place(
            mounted.root(),
            Point::default(),
            ProposedSize::unspecified(),
        );

        tree.paint(mounted.root(), 1.0).commands
    };

    tree.take_changed();

    let first = paint_now();

    // Brightness is a layer around the circle; the rest are not there yet.
    assert_eq!(
        only_layer(&first).color_matrix,
        Some(ColorMatrix::brightness(0.0))
    );

    degrees.set(90.0);
    flush_effects();

    assert!(tree.take_changed());

    radius.set(2.0);
    flush_effects();

    assert!(tree.take_changed());

    amount.set(0.5);
    flush_effects();

    assert!(tree.take_changed());

    let commands = paint_now();
    let brightness = only_layer(&commands);

    assert_eq!(brightness.color_matrix, Some(ColorMatrix::brightness(0.5)));

    let Command::Layer(blur) = &brightness.children[0] else {
        panic!("the blur");
    };

    assert_eq!(blur.blur, 2.0);

    let Command::Layer(turned) = &blur.children[0] else {
        panic!("the rotation");
    };

    assert!(near(turned.transform.expect("a transform").b, 1.0));

    // The same values again ask for nothing.
    degrees.set(90.0);
    radius.set(2.0);
    amount.set(0.5);
    flush_effects();

    assert!(!tree.take_changed());
}

#[test]
fn these_effects_change_neither_the_layout_nor_where_the_view_is_hit() {
    let tree = TreeRef::new();
    let view = square()
        .rotation_effect(45.0)
        .scale_effect(3.0)
        .blur(5.0)
        .blend_mode(BlendMode::Multiply)
        .brightness(0.2);
    let mounted = Mount::new(&tree, &view, EnvironmentValues::new());

    tree.size_that_fits(mounted.root(), ProposedSize::unspecified());
    tree.place(
        mounted.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );

    assert_eq!(
        tree.frame(mounted.root()),
        Some(Rect::new(0.0, 0.0, 40.0, 20.0))
    );
    // Where it is laid out, and not where it is drawn.
    assert!(
        !tree
            .hit_test(mounted.root(), Point::new(39.0, 19.0))
            .is_empty()
    );
    assert!(
        tree.hit_test(mounted.root(), Point::new(-10.0, -5.0))
            .is_empty()
    );
    assert!(
        tree.hit_test(mounted.root(), Point::new(41.0, 10.0))
            .is_empty()
    );
}

#[test]
fn an_anchor_options_default_is_the_centre() {
    assert_eq!(AnchorOptions::default().anchor, UnitPoint::CENTER);
    assert_eq!(UnitPoint::default(), UnitPoint::CENTER);
}

#[test]
fn a_filter_is_given_as_a_value_too() {
    let sepia = ColorFilter::Sepia(IntoProp::into_prop(0.5_f32));
    let commands = paint(&triangle().color_filter(sepia));

    assert_eq!(
        only_layer(&commands).color_matrix,
        Some(ColorMatrix::sepia(0.5))
    );
}

#[test]
fn an_amount_that_is_not_a_number_is_the_amount_that_changes_nothing() {
    for view in [
        square().contrast(f32::NAN),
        square().saturation(f32::NAN),
        square().brightness(f32::NAN),
        square().grayscale(f32::NAN),
        square().hue_rotation(f32::NAN),
        square().sepia(f32::NAN),
        square().color_invert_amount(f32::NAN),
    ] {
        let commands = paint(&view);

        assert_eq!(rect_of(&commands[0]).fill, style(red()));
    }
}

#[test]
fn a_scale_about_a_corner_moves_the_pivot_of_a_rotation_inside_it() {
    let commands = paint(
        &triangle()
            .rotation_effect(90.0)
            .scale_effect_with(2.0, |options| options.anchor(UnitPoint::new(0.0, 0.0))),
    );
    let layer = only_layer(&commands);
    let transform = layer.transform.expect("the rotation stays");

    // The centre of the frame, (20, 10), was twice as far from the corner it is scaled about.
    assert_eq!(transform.pivot, Point::new(40.0, 20.0));
    assert!(near(transform.b, 1.0));
}

#[test]
fn an_opacity_that_is_not_a_number_is_opaque() {
    let commands = paint(&square().opacity(f32::NAN).brightness(0.1));

    assert_eq!(
        rect_of(&commands[0]).fill,
        style(ColorMatrix::brightness(0.1).apply(red()))
    );
}

#[test]
fn a_multiplying_colour_that_is_not_a_number_multiplies_by_white() {
    let commands = paint(&square().color_multiply(Color::new(f32::NAN, 1.0, 1.0, 1.0)));

    assert_eq!(rect_of(&commands[0]).fill, style(red()));
}

#[test]
fn skew_and_flip_produce_the_expected_layer_matrices() {
    let commands = paint(&square().skew_effect(45.0, 0.0));
    let transform = only_layer(&commands).transform.expect("a skew layer");

    assert!(near(transform.a, 1.0) && near(transform.b, 0.0));
    assert!(near(transform.c, 1.0) && near(transform.d, 1.0));
    assert_eq!(transform.pivot, Point::new(20.0, 10.0));

    let commands = paint(&square().skew_y(45.0));
    let transform = only_layer(&commands).transform.expect("a vertical skew");

    assert!(near(transform.a, 1.0) && near(transform.b, 1.0));
    assert!(near(transform.c, 0.0) && near(transform.d, 1.0));

    let commands = paint(&square().skew_effect_with(45.0, 0.0, |options| {
        options.anchor(UnitPoint::new(0.0, 0.0))
    }));
    let transform = only_layer(&commands).transform.expect("anchored skew");

    assert_eq!(transform.pivot, Point::new(0.0, 0.0));

    let commands = paint(&square().flip_horizontal());
    let transform = only_layer(&commands).transform.expect("horizontal flip");

    assert_eq!((transform.a, transform.d), (-1.0, 1.0));

    let commands = paint(&square().flip_vertical());
    let transform = only_layer(&commands).transform.expect("vertical flip");

    assert_eq!((transform.a, transform.d), (1.0, -1.0));
}

#[test]
fn transform_effect_supports_arbitrary_2d_affine_matrices_and_handles_edge_cases() {
    use elg_geometry::Transform2D;

    // Pure translation skips the offscreen layer and translates commands directly.
    let commands = paint(&square().transform_effect(Transform2D::translation(10.0, 5.0)));

    assert_eq!(rect_of(&commands[0]).rect, Rect::new(10.0, 5.0, 40.0, 20.0));

    // Singular matrix draws nothing instead of emitting a degenerate quad.
    assert!(paint(&square().transform_effect(Transform2D::scale(0.0, 1.0))).is_empty());

    // Non-finite matrix falls back to identity.
    let nan_matrix = Transform2D::from_matrix(f32::NAN, 0.0, 0.0, 1.0, 0.0, 0.0);
    let commands = paint(&square().transform_effect(nan_matrix));

    assert_eq!(rect_of(&commands[0]).rect, Rect::new(0.0, 0.0, 40.0, 20.0));

    // Combined matrix + translation shifts commands and pivot together.
    let combo = Transform2D::skew(45.0, 0.0).translated(10.0, 5.0);
    let commands = paint(&square().transform_effect(combo));
    let layer = only_layer(&commands);
    let transform = layer.transform.expect("a transform");

    assert!(near(transform.c, 1.0));
    assert_eq!(transform.pivot, Point::new(30.0, 15.0));
    assert_eq!(
        rect_of(&layer.children[0]).rect,
        Rect::new(10.0, 5.0, 40.0, 20.0)
    );
}

#[test]
fn skew_and_transform_effects_animate_with_state() {
    use elg_geometry::Transform2D;

    let tree = TreeRef::new();
    let skew = State::new(0.0_f32);
    let view = square().skew_x(skew);
    let mounted = Mount::new(&tree, &view, EnvironmentValues::new());

    tree.size_that_fits(mounted.root(), ProposedSize::unspecified());
    tree.place(
        mounted.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );

    let initial = tree.paint(mounted.root(), 1.0).commands;
    assert!(matches!(initial[0], Command::Rect(_)));

    let _ = tree.take_changed();
    skew.set(30.0);
    flush_effects();
    assert!(tree.take_changed());

    let skewed = tree.paint(mounted.root(), 1.0).commands;
    let transform = only_layer(&skewed).transform.expect("skew layer");
    let expected = Transform2D::skew(30.0, 0.0);
    assert!(near(transform.c, expected.c));
}

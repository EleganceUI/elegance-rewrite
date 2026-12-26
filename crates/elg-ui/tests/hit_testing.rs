//! Where shapes and effects are hit: the cases of the C++ shape hit tests that do not need controls
//! or masks, and what the C++ code says about lines, effects and order.

use elg_geometry::{Alignment, CornerRadii, FillRule, Path, Point, ProposedSize, StrokeStyle};
use elg_paint::Color;
use elg_ui::{
    Circle, DecorationExt, EffectsExt, ElementId, EnvironmentValues, IntoShape, IntoView, Mount,
    Rectangle, Shape, ShapeExt, TreeRef, View, ViewExt, ZStack,
};

fn white() -> Color {
    Color::new(1.0, 1.0, 1.0, 1.0)
}

fn black() -> Color {
    Color::new(0.0, 0.0, 0.0, 1.0)
}

/// Puts the view in 100 by 100 and says what a point there hits, outermost first.
fn path_at(view: &View, point: Point) -> Vec<ElementId> {
    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, view, EnvironmentValues::new());
    let both = ProposedSize {
        width: Some(100.0),
        height: Some(100.0),
    };

    tree.size_that_fits(mounted.root(), both);
    tree.place(mounted.root(), Point::default(), both);

    tree.hit_test(mounted.root(), point)
}

fn hits(view: &View, x: f32, y: f32) -> bool {
    !path_at(view, Point::new(x, y)).is_empty()
}

/// A triangle pointing up: the top corners of its box are outside it.
fn triangle() -> Shape {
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
}

fn square() -> View {
    Rectangle.fill(white()).frame(100.0, 100.0)
}

#[test]
fn a_path_shape_takes_the_same_points_as_a_fill_a_clip_and_a_content_shape() {
    let views = [
        triangle().fill(white()).frame(100.0, 100.0),
        square().clip_shape(triangle()),
        square().content_shape(triangle()),
    ];

    for view in &views {
        assert!(hits(view, 50.0, 70.0));
        assert!(!hits(view, 5.0, 5.0));
    }
}

#[test]
fn rounded_shapes_leave_their_corners_out_everywhere() {
    let views = [
        Circle.fill(white()).frame(100.0, 100.0),
        square().clip_shape(Circle),
        square().content_shape(Circle),
    ];

    for view in &views {
        assert!(hits(view, 50.0, 50.0));
        assert!(!hits(view, 3.0, 3.0));
    }
}

#[test]
fn a_filled_shape_with_a_dashed_stroke_is_hit_inside_not_only_on_the_dashes() {
    let dashed = Rectangle
        .fill(white())
        .into_shape()
        .stroke_styled(
            black(),
            StrokeStyle {
                width: 2.0,
                dash: vec![4.0, 4.0],
                ..StrokeStyle::default()
            },
        )
        .frame(100.0, 100.0);

    assert!(hits(&dashed, 50.0, 50.0));
}

#[test]
fn a_corner_radius_larger_than_the_shape_is_hit_as_half_the_shorter_side_each_corner_on_its_own() {
    let shape = |radii| {
        Shape::rounded_rectangle_radii(radii)
            .fill(white())
            .frame(100.0, 60.0)
    };

    // Only the top left is that round: a quarter circle of 30 points of a 100 by 60 shape.
    let corner = shape(CornerRadii {
        top_left: 9999.0,
        ..CornerRadii::default()
    });

    assert!(!hits(&corner, 1.0, 1.0));
    assert!(hits(&corner, 99.0, 1.0));
    assert!(hits(&corner, 1.0, 59.0));
    assert!(hits(&corner, 99.0, 59.0));
    assert!(hits(&corner, 50.0, 30.0));

    // Two corners on a side as large as they can be: that side is a half circle.
    let side = shape(CornerRadii {
        top_right: 9999.0,
        bottom_right: 9999.0,
        ..CornerRadii::default()
    });

    assert!(hits(&side, 1.0, 1.0));
    assert!(!hits(&side, 99.0, 1.0));
    assert!(!hits(&side, 99.0, 59.0));
    assert!(hits(&side, 1.0, 59.0));

    // All four: a pill, as a capsule is.
    let pill = Shape::rounded_rectangle(9999.0)
        .fill(white())
        .frame(100.0, 60.0);

    assert!(!hits(&pill, 1.0, 1.0));
    assert!(!hits(&pill, 99.0, 59.0));
    assert!(hits(&pill, 50.0, 1.0));
    assert!(hits(&pill, 5.0, 30.0));
    assert!(hits(&pill, 95.0, 30.0));
}

#[test]
fn a_shape_is_hit_inside_its_frame_and_not_on_its_right_and_bottom_edges() {
    let view = Rectangle.fill(white()).frame(100.0, 100.0);

    assert!(hits(&view, 0.0, 0.0));
    assert!(hits(&view, 99.9, 99.9));
    assert!(!hits(&view, 100.0, 50.0));
    assert!(!hits(&view, 50.0, 100.0));
    assert!(!hits(&view, -0.1, 50.0));
}

#[test]
fn a_shape_with_only_a_line_is_hit_on_the_line_and_does_not_block_what_it_outlines() {
    // Centred: 2 points either side of the edge, so 2 in and 2 out.
    let centred = Rectangle.stroke(black(), 4.0).frame(100.0, 100.0);

    assert!(hits(&centred, 1.0, 50.0));
    // Half the line is outside the frame, and is hit there.
    assert!(hits(&centred, -1.0, 50.0));
    assert!(!hits(&centred, -3.0, 50.0));
    assert!(hits(&centred, 50.0, 98.5));
    assert!(!hits(&centred, 3.0, 50.0));
    assert!(!hits(&centred, 50.0, 50.0));

    // Inside the edge: the 4 points of the line.
    let inside = Rectangle.stroke_border(black(), 4.0).frame(100.0, 100.0);

    assert!(hits(&inside, 1.0, 50.0));
    // None of it is outside the frame.
    assert!(!hits(&inside, -1.0, 50.0));
    assert!(hits(&inside, 3.5, 50.0));
    assert!(!hits(&inside, 5.0, 50.0));
    assert!(!hits(&inside, 50.0, 50.0));

    // A line over a fill does not stop the pointer reaching what is under it.
    let over = ZStack::new()
        .child(Rectangle.fill(white()))
        .child(Rectangle.stroke_border(black(), 2.0))
        .into_view();
    let path = path_at(&over, Point::new(50.0, 50.0));

    assert_eq!(path.len(), 2);
}

#[test]
fn a_dashed_line_is_hit_on_the_dashes_and_not_in_the_gaps() {
    let dashed = Rectangle
        .into_shape()
        .stroke_styled(
            black(),
            StrokeStyle {
                width: 4.0,
                dash: vec![10.0, 10.0],
                ..StrokeStyle::default()
            },
        )
        .frame(100.0, 100.0);

    assert!(hits(&dashed, 5.0, 0.0));
    assert!(!hits(&dashed, 15.0, 0.0));
    assert!(!hits(&dashed, 50.0, 50.0));
}

#[test]
fn a_content_shape_takes_the_hit_even_where_the_content_does_not() {
    // A 20 by 20 square in the middle of 100 by 100.
    let content = Rectangle
        .fill(white())
        .frame(20.0, 20.0)
        .frame(100.0, 100.0);
    let plain = content.clone();
    let shaped = content.content_shape(Rectangle);

    // Outside the square: nothing, and with the shape the effect itself.
    assert!(!hits(&plain, 90.0, 90.0));
    assert_eq!(path_at(&shaped, Point::new(90.0, 90.0)).len(), 1);

    // On it: the shape's effect, and what is under the pointer is noted below.
    assert!(path_at(&shaped, Point::new(50.0, 50.0)).len() > 1);
}

#[test]
fn a_clip_shape_stops_the_pointer_outside_it_and_a_view_that_ignores_the_pointer_is_skipped() {
    // Content that spills past its 50 by 50 frame is hit at (80, 80), unless it is clipped.
    let spill = |clipped: bool| {
        let view = Rectangle
            .fill(white())
            .frame(100.0, 100.0)
            .frame_with(|o| o.width(50.0).height(50.0).alignment(Alignment::TOP_LEADING));

        if clipped { view.clipped() } else { view }
    };

    assert!(hits(&spill(false), 80.0, 80.0));
    assert!(!hits(&spill(true), 80.0, 80.0));
    assert!(hits(&spill(true), 25.0, 25.0));

    // A view in front that ignores the pointer lets it through to the one behind.
    let stacked = ZStack::new()
        .child(Rectangle.fill(white()))
        .child(Rectangle.fill(black()).allows_hit_testing(false))
        .into_view();
    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &stacked, EnvironmentValues::new());
    let both = ProposedSize {
        width: Some(100.0),
        height: Some(100.0),
    };

    tree.place(mounted.root(), Point::default(), both);

    let path = tree.hit_test(mounted.root(), Point::new(50.0, 50.0));
    let children = tree.children(mounted.root());

    assert_eq!(path, vec![mounted.root(), children[0]]);
}

#[test]
fn an_offset_moves_where_the_content_is_hit() {
    let view = Rectangle.fill(white()).frame(10.0, 10.0).offset(50.0, 0.0);

    assert!(hits(&view, 55.0, 5.0));
    assert!(!hits(&view, 5.0, 5.0));
}

#[test]
fn the_view_in_front_takes_the_hit_and_a_z_index_changes_which_that_is() {
    let build = |first_in_front: bool| {
        let first = Rectangle.fill(white());
        let second = Rectangle.fill(black());

        if first_in_front {
            ZStack::new()
                .child(first.z_index(1.0))
                .child(second)
                .into_view()
        } else {
            ZStack::new().child(first).child(second).into_view()
        }
    };

    for (first_in_front, front) in [(false, 1), (true, 0)] {
        let view = build(first_in_front);
        let tree = TreeRef::new();
        let mounted = Mount::new(&tree, &view, EnvironmentValues::new());
        let both = ProposedSize {
            width: Some(100.0),
            height: Some(100.0),
        };

        tree.place(mounted.root(), Point::default(), both);

        let path = tree.hit_test(mounted.root(), Point::new(50.0, 50.0));
        let children = tree.children(mounted.root());

        assert_eq!(path[1], children[front], "first in front: {first_in_front}");
    }
}

#[test]
fn a_mask_takes_no_hits_and_limits_the_contents_to_where_it_would_be_hit() {
    // The content is hit only where the mask is: the square's corners are outside the circle.
    let masked = square().mask(Circle.into_shape());

    assert!(hits(&masked, 50.0, 50.0));
    assert!(!hits(&masked, 2.0, 2.0));

    // And a square mask over a circle does not take the corner.
    let circle = Circle.fill(white()).frame(100.0, 100.0).mask(Rectangle);

    assert!(hits(&circle, 50.0, 50.0));
    assert!(!hits(&circle, 2.0, 2.0));

    // The mask is not in the path: only the content is.
    let path = path_at(&masked, Point::new(50.0, 50.0));

    assert_eq!(path.len(), 3);
}

#[test]
fn a_background_is_hit_where_the_content_is_not_and_an_overlay_takes_the_hit_first() {
    // The content is a 20 by 20 square in the middle; its background fills all of it.
    let small = Rectangle.fill(white()).frame(20.0, 20.0);
    let behind = small.clone().frame(100.0, 100.0).background(black());
    let in_front = small.frame(100.0, 100.0).overlay(Rectangle.fill(black()));

    // A background takes the hit where the content has none, a content takes it over a background.
    assert!(hits(&behind, 90.0, 90.0));

    let tree = TreeRef::new();
    let both = ProposedSize {
        width: Some(100.0),
        height: Some(100.0),
    };

    for (view, front_is_decoration) in [(&behind, false), (&in_front, true)] {
        let mounted = Mount::new(&tree, view, EnvironmentValues::new());

        tree.place(mounted.root(), Point::default(), both);

        let path = tree.hit_test(mounted.root(), Point::new(50.0, 50.0));
        let parts = tree.children(mounted.root());

        // Content first, decoration second, as they are made.
        let (content, decoration) = (parts[0], parts[1]);
        let expected = if front_is_decoration {
            decoration
        } else {
            content
        };

        assert_eq!(
            path[1], expected,
            "decoration in front: {front_is_decoration}"
        );
    }
}

#[test]
fn a_decoration_does_not_change_the_size_and_is_offered_the_contents_size_aligned_in_it() {
    let tree = TreeRef::new();
    let view = Rectangle.fill(white()).frame(40.0, 40.0).overlay_aligned(
        Rectangle.frame(10.0, 10.0),
        elg_geometry::Alignment::BOTTOM_TRAILING,
    );
    let mounted = Mount::new(&tree, &view, EnvironmentValues::new());
    let root = mounted.root();

    assert_eq!(
        tree.size_that_fits(root, ProposedSize::unspecified()),
        elg_geometry::Size::new(40.0, 40.0)
    );

    tree.place(root, Point::new(5.0, 5.0), ProposedSize::unspecified());

    let parts = tree.children(root);

    assert_eq!(
        tree.frame(parts[1]),
        Some(elg_geometry::Rect::new(35.0, 35.0, 10.0, 10.0))
    );
}

/// Two squares one inside the other, both drawn the same way round.
fn nested_squares(rule: FillRule) -> Shape {
    Shape::custom(
        |r| {
            let mut path = Path::new();

            for inset in [0.0, 30.0] {
                let (x0, y0, x1, y1) = (
                    r.x + inset,
                    r.y + inset,
                    r.max_x() - inset,
                    r.max_y() - inset,
                );

                path.move_to(Point::new(x0, y0))
                    .line_to(Point::new(x1, y0))
                    .line_to(Point::new(x1, y1))
                    .line_to(Point::new(x0, y1))
                    .close();
            }

            path
        },
        rule,
    )
}

#[test]
fn the_fill_rule_decides_whether_an_inner_outline_of_the_same_direction_is_a_hole() {
    let non_zero = nested_squares(FillRule::NonZero)
        .fill(white())
        .frame(100.0, 100.0);
    let even_odd = nested_squares(FillRule::EvenOdd)
        .fill(white())
        .frame(100.0, 100.0);

    // Between the squares both rules are inside; in the middle only non-zero is.
    assert!(hits(&non_zero, 10.0, 50.0));
    assert!(hits(&even_odd, 10.0, 50.0));
    assert!(hits(&non_zero, 50.0, 50.0));
    assert!(!hits(&even_odd, 50.0, 50.0));
}

#[test]
fn a_circle_is_the_largest_that_fits_and_centred_and_a_capsule_is_round_at_the_ends() {
    let circle = Circle.fill(white()).frame(100.0, 60.0);

    assert!(hits(&circle, 50.0, 30.0));
    assert!(hits(&circle, 22.0, 30.0));
    assert!(hits(&circle, 78.0, 30.0));
    // Outside the 60 wide circle, though inside the frame.
    assert!(!hits(&circle, 10.0, 30.0));
    assert!(!hits(&circle, 90.0, 30.0));

    let capsule = Shape::capsule().fill(white()).frame(100.0, 40.0);

    assert!(!hits(&capsule, 1.0, 1.0));
    assert!(!hits(&capsule, 99.0, 39.0));
    assert!(hits(&capsule, 50.0, 1.0));
    assert!(hits(&capsule, 2.0, 20.0));
}

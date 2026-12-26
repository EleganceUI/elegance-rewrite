//! Tests for animatable reactive shadows, text shadows/outlines, and opt-in transform-aware hit
//! testing in `elg-ui`.

mod common;

use common::environment_with_fonts;
use elg_animation::{Animation, set_frame_time};
use elg_geometry::{FillRule, Path, Point, ProposedSize, Transform2D};
use elg_paint::{Color, Shadow, TextShadow, TextStroke, UnitPoint};
use elg_platform::{Modifiers, PointerButton};
use elg_reactive::{State, flush_effects};
use elg_render::display::{Command, GlyphRun};
use elg_ui::{
    EffectsExt, EnvironmentValues, EventDispatcher, EventExt, FocusManager, ForEach,
    ImplicitAnimationExt, IntoView, Mount, PointerKind, Prop, Rectangle, ShadowToken, Shape,
    ShapeExt, StyledText, Text, TextExt, TreeRef, VStack, View, ViewExt, ZStack,
};
use std::cell::RefCell;
use std::rc::Rc;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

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
    .fill(Color::rgb(0.8, 0.2, 0.2))
    .frame(40.0, 20.0)
}

#[test]
fn animating_shadow_and_inner_shadow_glide_on_single_shape_and_layer_paths() {
    set_frame_time(0.0);

    let low = Shadow::new(Color::new(0.0, 0.0, 0.0, 0.2), 2.0, 0.0, 2.0, 0.0);
    let high = Shadow::new(Color::new(1.0, 0.0, 0.0, 0.8), 10.0, 8.0, 10.0, 4.0);

    // 1. Analytical single-shape drop shadow path.
    let drop_state = State::new(low);
    let view = Rectangle
        .fill(Color::WHITE)
        .frame(40.0, 20.0)
        .shadow(drop_state)
        .animation(Animation::linear(1.0), drop_state);

    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &view, EnvironmentValues::new());
    tree.place_settled(
        mounted.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );

    drop_state.set(high);
    flush_effects();

    set_frame_time(0.5);
    let mid_list = tree.paint(mounted.root(), 1.0);
    assert!(mid_list.animating);
    let Command::BoxShadow(mid_shadow) = &mid_list.commands[0] else {
        panic!("expected analytical BoxShadow: {:?}", mid_list.commands);
    };
    assert!(near(mid_shadow.radius, 6.0), "radius={}", mid_shadow.radius);
    assert!(near(mid_shadow.color.r, 0.5) && near(mid_shadow.color.a, 0.5));
    // Mid offset = (4, 6), mid spread = 2 -> rect (0+4-2, 0+6-2, 40+4, 20+4) = (2, 4, 44, 24).
    assert!(near(mid_shadow.rect.x, 2.0) && near(mid_shadow.rect.y, 4.0));
    assert!(near(mid_shadow.rect.width, 44.0) && near(mid_shadow.rect.height, 24.0));

    set_frame_time(1.0);
    let end_list = tree.paint(mounted.root(), 1.0);
    assert!(!end_list.animating);
    let Command::BoxShadow(end_shadow) = &end_list.commands[0] else {
        panic!("expected analytical BoxShadow");
    };
    assert!(near(end_shadow.radius, 10.0));
    assert!(near(end_shadow.color.r, 1.0) && near(end_shadow.color.a, 0.8));

    // 2. Analytical single-shape inner shadow path.
    set_frame_time(0.0);
    let inner_state = State::new(low);
    let inner_view = Rectangle
        .fill(Color::WHITE)
        .frame(40.0, 20.0)
        .inner_shadow(inner_state)
        .animation(Animation::linear(1.0), inner_state);

    let tree2 = TreeRef::new();
    let mounted2 = Mount::new(&tree2, &inner_view, EnvironmentValues::new());
    tree2.place_settled(
        mounted2.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );

    inner_state.set(high);
    flush_effects();

    set_frame_time(0.5);
    let mid_inner_list = tree2.paint(mounted2.root(), 1.0);
    assert!(mid_inner_list.animating);
    let Command::InnerShadow(mid_inner) = &mid_inner_list.commands[1] else {
        panic!(
            "expected analytical InnerShadow: {:?}",
            mid_inner_list.commands
        );
    };
    assert!(near(mid_inner.radius, 6.0));
    assert!(near(mid_inner.offset.x, 4.0) && near(mid_inner.offset.y, 6.0));
    assert!(near(mid_inner.spread, 2.0));
    assert!(near(mid_inner.color.r, 0.5) && near(mid_inner.color.a, 0.5));

    // 3. Layer path (non-single-shape Path).
    set_frame_time(0.0);
    let layer_state = State::new(low);
    let layer_view = triangle()
        .shadow(layer_state)
        .animation(Animation::linear(1.0), layer_state);

    let tree3 = TreeRef::new();
    let mounted3 = Mount::new(&tree3, &layer_view, EnvironmentValues::new());
    tree3.place_settled(
        mounted3.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );

    layer_state.set(high);
    flush_effects();

    set_frame_time(0.5);
    let mid_layer_list = tree3.paint(mounted3.root(), 1.0);
    assert!(mid_layer_list.animating);
    let Command::Layer(layer) = &mid_layer_list.commands[0] else {
        panic!("expected Layer: {:?}", mid_layer_list.commands);
    };
    let ls = layer.shadow.expect("layer shadow");
    assert!(near(ls.radius, 6.0) && near(ls.x, 4.0) && near(ls.y, 6.0) && near(ls.spread, 2.0));
    assert!(near(ls.color.r, 0.5) && near(ls.color.a, 0.5));

    set_frame_time(0.0);
}

#[test]
fn shadow_accepts_token_closure_and_updates_in_place() {
    let token = ShadowToken {
        x: 1.0,
        y: 3.0,
        blur: 6.0,
        color: Color::rgb(0.0, 0.0, 1.0),
        opacity: 0.5,
    };
    let elevated = State::new(false);
    let view = Rectangle
        .fill(Color::WHITE)
        .frame(40.0, 20.0)
        .shadow(move || {
            if elevated.get() {
                Shadow::new(Color::BLACK, 12.0, 0.0, 6.0, 2.0)
            } else {
                Shadow::from(token)
            }
        });

    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &view, EnvironmentValues::new());
    tree.place_settled(
        mounted.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );

    let first = tree.paint(mounted.root(), 1.0).commands;
    let Command::BoxShadow(s0) = &first[0] else {
        panic!("expected BoxShadow: {first:?}");
    };
    assert!(near(s0.radius, 6.0) && near(s0.color.b, 1.0) && near(s0.color.a, 0.5));

    elevated.set(true);
    flush_effects();
    let second = tree.paint(mounted.root(), 1.0).commands;
    let Command::BoxShadow(s1) = &second[0] else {
        panic!("expected BoxShadow: {second:?}");
    };
    assert!(near(s1.radius, 12.0));

    // Also accepts ShadowToken directly and updates in place across ForEach reconciliation.
    let version = State::new(0_u32);
    let items = Prop::from_fn(move || vec![(1_u32, version.get())]);
    let list_view = VStack::new().spacing(0.0).child(ForEach::new(
        items,
        |item| item.0,
        move |item| {
            if item.1 == 0 {
                Rectangle.fill(Color::WHITE).frame(40.0, 20.0).shadow(token)
            } else {
                Rectangle
                    .fill(Color::WHITE)
                    .frame(40.0, 20.0)
                    .shadow(Shadow::new(Color::WHITE, 14.0, 2.0, 4.0, 0.0))
            }
        },
    ));
    let tree2 = TreeRef::new();
    let m2 = Mount::new(&tree2, &list_view.into_view(), EnvironmentValues::new());
    tree2.place_settled(m2.root(), Point::default(), ProposedSize::unspecified());
    let row_before = tree2.children(tree2.children(m2.root())[0])[0];

    version.set(1);
    flush_effects();
    tree2.place_settled(m2.root(), Point::default(), ProposedSize::unspecified());
    let row_after = tree2.children(tree2.children(m2.root())[0])[0];
    assert_eq!(
        row_after, row_before,
        "shadow update should reuse EffectElement in place"
    );
    let updated = tree2.paint(m2.root(), 1.0).commands;
    let Command::BoxShadow(su) = &updated[0] else {
        panic!("expected BoxShadow: {updated:?}");
    };
    assert!(near(su.radius, 14.0));
}

fn first_glyph_run(commands: &[Command]) -> &GlyphRun {
    commands
        .iter()
        .find_map(|c| match c {
            Command::Glyphs(run) => Some(run),
            _ => None,
        })
        .expect("a GlyphRun")
}

#[test]
fn text_shadow_and_text_stroke_work_on_text_styled_text_and_environment_and_update_in_place() {
    let env = environment_with_fonts();
    let shadow = TextShadow::new(Color::rgb(0.0, 0.0, 0.0).with_alpha(0.6), 4.0, 1.0, 2.0);
    let shadow2 = TextShadow::new(Color::rgb(1.0, 0.0, 0.0), 2.0, 0.0, 3.0);
    let stroke_width = State::new(1.5_f32);
    let version = State::new(0_u32);
    let items = Prop::from_fn(move || vec![(1_u32, version.get())]);

    // Direct modifiers on Text (with reactive stroke width), wrapped in ForEach to test in-place update.
    let list_view = VStack::new().spacing(0.0).child(ForEach::new(
        items,
        |item| item.0,
        move |item| {
            if item.1 == 0 {
                Text::new("Caption")
                    .text_shadow(shadow)
                    .text_stroke(Color::BLACK, stroke_width)
                    .into_view()
            } else {
                Text::new("Caption")
                    .text_shadow_with(|s| {
                        s.color(Color::rgb(1.0, 0.0, 0.0)).radius(2.0).x(0.0).y(3.0)
                    })
                    .text_outline(Color::WHITE, 1.0)
                    .into_view()
            }
        },
    ));
    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &list_view.into_view(), env.clone());
    let root = mounted.root();
    tree.place_settled(root, Point::default(), ProposedSize::unspecified());
    let text_el_before = tree.children(tree.children(root)[0])[0];

    let commands = tree.paint(root, 1.0).commands;
    let run = first_glyph_run(&commands);
    assert_eq!(run.shadow, Some(shadow));
    assert_eq!(run.stroke, Some(TextStroke::new(Color::BLACK, 1.5)));

    // Reactive update changes stroke width without requiring relayout.
    stroke_width.set(2.5);
    flush_effects();
    assert!(!tree.needs_arrange(root));
    let commands2 = tree.paint(root, 1.0).commands;
    assert_eq!(
        first_glyph_run(&commands2).stroke,
        Some(TextStroke::new(Color::BLACK, 2.5))
    );

    // In-place update preserves ElementId and applies new shadow/outline.
    version.set(1);
    flush_effects();
    tree.place_settled(root, Point::default(), ProposedSize::unspecified());
    let text_el_after = tree.children(tree.children(root)[0])[0];
    assert_eq!(text_el_after, text_el_before, "Text should update in place");
    let commands3 = tree.paint(root, 1.0).commands;
    let run3 = first_glyph_run(&commands3);
    assert_eq!(run3.shadow, Some(shadow2));
    assert_eq!(run3.stroke, Some(TextStroke::new(Color::WHITE, 1.0)));

    // Environment propagation through TextExt reaches both Text and StyledText.
    let subtree = VStack::new()
        .child(Text::new("Env"))
        .child(StyledText::new(["Styled"]))
        .text_shadow(shadow)
        .text_stroke(Color::rgb(0.0, 1.0, 0.0), 2.0);
    let tree2 = TreeRef::new();
    let mounted2 = Mount::new(&tree2, &subtree, env);
    tree2.place_settled(
        mounted2.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );
    let sub_commands = tree2.paint(mounted2.root(), 1.0).commands;
    let glyph_runs: Vec<&GlyphRun> = sub_commands
        .iter()
        .filter_map(|c| match c {
            Command::Glyphs(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(glyph_runs.len(), 2);
    for r in glyph_runs {
        assert_eq!(r.shadow, Some(shadow));
        assert_eq!(
            r.stroke,
            Some(TextStroke::new(Color::rgb(0.0, 1.0, 0.0), 2.0))
        );
    }
}

fn click_at(dispatcher: &mut EventDispatcher, x: f32, y: f32) {
    let at = Point::new(x, y);
    dispatcher.pointer_button(
        PointerKind::Down,
        at,
        PointerButton::Left,
        1,
        Modifiers::default(),
    );
    dispatcher.pointer_button(
        PointerKind::Up,
        at,
        PointerButton::Left,
        1,
        Modifiers::default(),
    );
}

#[test]
fn opt_in_transformed_hit_testing_inverts_rotation_scale_and_nested_transforms() {
    // 1. Default behavior: a 100x20 bar at (0, 0) rotated 90deg about center (50, 10).
    // Visually it spans x: [40, 60], y: [-40, 60]; in layout space it spans x: [0, 100], y: [0, 20].
    let default_clicks = Rc::new(RefCell::new(0usize));
    let dc = default_clicks.clone();
    let default_view = ZStack::new()
        .child(
            Rectangle
                .fill(Color::WHITE)
                .frame(100.0, 20.0)
                .on_click(move |_| *dc.borrow_mut() += 1)
                .rotation_effect(90.0),
        )
        .frame(200.0, 200.0);

    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &default_view, EnvironmentValues::new());
    tree.place_settled(
        mounted.root(),
        Point::default(),
        ProposedSize {
            width: Some(200.0),
            height: Some(200.0),
        },
    );
    let mut dispatcher = EventDispatcher::new(&tree, mounted.root(), FocusManager::new(&tree));

    // Center of ZStack places the 100x20 bar at x=[50, 150], y=[90, 110], pivot=(100, 100).
    // Layout-only hit at (60, 100) hits by default; visually-rotated end at (100, 60) misses.
    click_at(&mut dispatcher, 60.0, 100.0);
    assert_eq!(*default_clicks.borrow(), 1);
    click_at(&mut dispatcher, 100.0, 60.0);
    assert_eq!(*default_clicks.borrow(), 1);

    // 2. Opt-in via `.hit_test_transformed(true)`: visually-rotated end (100, 60) now hits and
    // delivers the inverse-transformed local coordinates, while old un-rotated area (60, 100) misses.
    let transformed_clicks = Rc::new(RefCell::new(0usize));
    let last_local = Rc::new(RefCell::new(None::<Point>));
    let tc = transformed_clicks.clone();
    let ll = last_local.clone();
    let opt_in_view = ZStack::new()
        .child(
            Rectangle
                .fill(Color::WHITE)
                .frame(100.0, 20.0)
                .on_pointer(move |event| {
                    if event.kind == PointerKind::Down {
                        *ll.borrow_mut() = Some(event.location);
                    }
                    false
                })
                .on_click(move |_| *tc.borrow_mut() += 1)
                .rotation_effect(90.0)
                .hit_test_transformed(true),
        )
        .frame(200.0, 200.0);

    let tree2 = TreeRef::new();
    let mounted2 = Mount::new(&tree2, &opt_in_view, EnvironmentValues::new());
    tree2.place_settled(
        mounted2.root(),
        Point::default(),
        ProposedSize {
            width: Some(200.0),
            height: Some(200.0),
        },
    );
    let mut dispatcher2 = EventDispatcher::new(&tree2, mounted2.root(), FocusManager::new(&tree2));

    // Old layout spot (60, 100) is no longer visually covered -> misses!
    click_at(&mut dispatcher2, 60.0, 100.0);
    assert_eq!(*transformed_clicks.borrow(), 0);

    // Visual rotated spot (100, 60) is 40px above center (100, 100) -> inverse of +90deg CW is
    // 40px LEFT of center = (60, 100) in layout coordinates, which is inside [50..150, 90..110]!
    click_at(&mut dispatcher2, 100.0, 60.0);
    assert_eq!(*transformed_clicks.borrow(), 1);
    let recorded = last_local.borrow().expect("pointer delivered");
    // Event coordinates in `on_pointer` are local to the element's frame origin (50, 90) -> (10, 10)!
    assert!(
        near(recorded.x, 10.0) && near(recorded.y, 10.0),
        "expected inverse-mapped local point (10, 10), got {recorded:?}"
    );

    // 3. Nested scale + rotation + per-effect `AnchorOptions::hit_test_transformed(true)`.
    let nested_clicks = Rc::new(RefCell::new(0usize));
    let nc = nested_clicks.clone();
    let nested_view = ZStack::new()
        .child(
            Rectangle
                .fill(Color::WHITE)
                .frame(20.0, 20.0)
                .on_click(move |_| *nc.borrow_mut() += 1)
                .scale_effect_with(2.0, |o| {
                    o.anchor(UnitPoint::CENTER).hit_test_transformed(true)
                })
                .transform_effect_with(Transform2D::translation(30.0, 0.0), |o| {
                    o.hit_test_transformed(true)
                }),
        )
        .frame(200.0, 200.0);

    let tree3 = TreeRef::new();
    let mounted3 = Mount::new(&tree3, &nested_view, EnvironmentValues::new());
    tree3.place_settled(
        mounted3.root(),
        Point::default(),
        ProposedSize {
            width: Some(200.0),
            height: Some(200.0),
        },
    );
    let mut dispatcher3 = EventDispatcher::new(&tree3, mounted3.root(), FocusManager::new(&tree3));

    // Original box is [90..110, 90..110]; scaled 2x -> [80..120, 80..120]; translated +30x -> [110..150, 80..120].
    click_at(&mut dispatcher3, 145.0, 100.0);
    assert_eq!(*nested_clicks.borrow(), 1);
    click_at(&mut dispatcher3, 95.0, 100.0);
    assert_eq!(
        *nested_clicks.borrow(),
        1,
        "original un-translated position should miss"
    );

    // 4. Singular transform (scale 0) cleanly misses without panicking.
    let singular_clicks = Rc::new(RefCell::new(0usize));
    let sc = singular_clicks.clone();
    let singular_view = Rectangle
        .fill(Color::WHITE)
        .frame(40.0, 40.0)
        .on_click(move |_| *sc.borrow_mut() += 1)
        .scale_effect(0.0)
        .hit_test_transformed(true);

    let tree4 = TreeRef::new();
    let mounted4 = Mount::new(&tree4, &singular_view, EnvironmentValues::new());
    tree4.place_settled(
        mounted4.root(),
        Point::default(),
        ProposedSize {
            width: Some(40.0),
            height: Some(40.0),
        },
    );
    let mut dispatcher4 = EventDispatcher::new(&tree4, mounted4.root(), FocusManager::new(&tree4));
    click_at(&mut dispatcher4, 20.0, 20.0);
    assert_eq!(*singular_clicks.borrow(), 0);
}

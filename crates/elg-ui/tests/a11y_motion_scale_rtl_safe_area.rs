//! Reduced motion, dynamic text scale, RTL layout direction, BiDi text alignment, and safe-area
//! inset modifiers in `elg-ui`.

mod common;

use common::{Window, square};
use elg_animation::{
    Animation, LayoutAnimationScope, REDUCED_MOTION_DURATION, ReducedMotionScope, Transition,
    set_frame_time, take_flush_animation, with_animation,
};
use elg_geometry::{
    Alignment, EdgeInsets, Edges, HorizontalAlignment, LayoutDirection, Rect, SafeAreaInsets,
    VerticalAlignment,
};
use elg_reactive::State;
use elg_ui::{
    DynamicTypeScaleKey, ElementId, Environment, EnvironmentExt, EnvironmentValues, ForEach,
    HStack, If, ImplicitAnimationExt, IntoView, LayoutDirectionKey, ReducedMotionKey,
    SafeAreaInsetsKey, StyledText, Text, TextAlignment, TextExt, TextField, TextRun, TextScaleKey,
    TransitionExt, VStack, ViewExt, ZStack,
};

fn frame(window: &mut Window) {
    window.frame();

    let scope = LayoutAnimationScope::new(take_flush_animation());

    window.relayout();
    drop(scope);

    elg_reactive::end_update();
}

fn drawn(window: &Window, id: ElementId) -> Rect {
    window.tree.frame(id).unwrap()
}

fn leaf_at(window: &Window, x: f32, y: f32) -> ElementId {
    *window
        .path_at(x, y)
        .last()
        .expect("expected an element at point")
}

#[test]
fn environment_keys_have_expected_defaults_and_popup_resets_safe_area_only() {
    let mut env = EnvironmentValues::new();

    assert!(!env.get::<ReducedMotionKey>());
    assert_eq!(env.get::<DynamicTypeScaleKey>(), 1.0);
    assert_eq!(env.get::<TextScaleKey>(), 1.0);
    assert_eq!(
        env.get::<LayoutDirectionKey>(),
        LayoutDirection::LeftToRight
    );
    assert_eq!(env.get::<SafeAreaInsetsKey>(), SafeAreaInsets::ZERO);

    env.set::<ReducedMotionKey>(true);
    env.set::<DynamicTypeScaleKey>(1.5);
    env.set::<LayoutDirectionKey>(LayoutDirection::RightToLeft);
    env.set::<SafeAreaInsetsKey>(SafeAreaInsets::new(44.0, 0.0, 34.0, 0.0));

    let popup = env.for_popup();

    assert!(popup.get::<ReducedMotionKey>());
    assert_eq!(popup.get::<DynamicTypeScaleKey>(), 1.5);
    assert_eq!(
        popup.get::<LayoutDirectionKey>(),
        LayoutDirection::RightToLeft
    );
    assert_eq!(popup.get::<SafeAreaInsetsKey>(), SafeAreaInsets::ZERO);
}

#[test]
fn reduced_motion_snaps_layout_animations_unless_explicitly_opted_out() {
    set_frame_time(100.0);

    let items = State::new(vec![1, 2, 3]);
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(ForEach::new(
                items,
                |item| *item,
                |_| square().frame(20.0, 20.0),
            ))
            .into_view()
            .reduced_motion(true),
    );

    frame(&mut window);

    let second = leaf_at(&window, 5.0, 25.0);
    assert_eq!(drawn(&window, second).y, 20.0);

    // Default animation respects reduced motion and snaps layout immediately.
    with_animation(Animation::linear(1.0), || items.set(vec![2, 3]));
    frame(&mut window);

    assert_eq!(drawn(&window, second).y, 0.0);

    // Opting out of reduced motion lets an explicit animation still glide.
    let third = leaf_at(&window, 5.0, 25.0);
    with_animation(Animation::linear(1.0).ignores_reduced_motion(true), || {
        items.set(vec![3])
    });
    frame(&mut window);

    assert_eq!(drawn(&window, third).y, 20.0);
    set_frame_time(100.5);
    assert!((drawn(&window, third).y - 10.0).abs() < 0.01);

    set_frame_time(0.0);
}

#[test]
fn reduced_motion_scope_snaps_implicit_layout_animations() {
    set_frame_time(200.0);

    let moved = State::new(false);
    let mut window = Window::fill(
        VStack::new()
            .spacing(0.0)
            .child(If::new(move || !moved.get(), square().frame(20.0, 20.0)))
            .child(square().frame(20.0, 20.0))
            .into_view()
            .animation(Animation::linear(1.0), moved),
    );

    frame(&mut window);

    let second = leaf_at(&window, 5.0, 25.0);
    assert_eq!(drawn(&window, second).y, 20.0);

    let _reduced = ReducedMotionScope::new(true);
    moved.set(true);
    frame(&mut window);

    assert_eq!(drawn(&window, second).y, 0.0);

    set_frame_time(0.0);
}

#[test]
fn reduced_motion_replaces_spatial_transitions_with_short_opacity_fades() {
    set_frame_time(300.0);

    let shown = State::new(false);
    let mut window = Window::fill(
        If::new(
            move || shown.get(),
            square().frame(40.0, 40.0).transition(Transition::slide()),
        )
        .into_view()
        .reduced_motion(true),
    );

    frame(&mut window);

    with_animation(Animation::linear(1.0), || shown.set(true));
    frame(&mut window);

    // Shortly after start: still animating as a short fade, with zero horizontal slide offset.
    set_frame_time(300.04);
    let mid = window.tree.paint(window.root, 1.0);
    assert!(mid.animating, "fade should still be animating at 40ms");

    // Once past REDUCED_MOTION_DURATION, the fade finishes even though the original was 1.0s.
    set_frame_time(300.0 + REDUCED_MOTION_DURATION + 0.05);
    let done = window.tree.paint(window.root, 1.0);
    assert!(
        !done.animating,
        "reduced transition should finish within REDUCED_MOTION_DURATION"
    );

    set_frame_time(0.0);
}

#[test]
fn dynamic_type_scale_scales_text_styled_text_and_text_field_and_rejects_bad_values() {
    let base_text = Window::sized(Text::new("Hello World"), 400.0, 100.0);
    let scaled_text = Window::sized(
        Text::new("Hello World").dynamic_type_scale(2.0),
        400.0,
        100.0,
    );
    let bad_text = Window::sized(Text::new("Hello World").text_scale(f32::NAN), 400.0, 100.0);

    let base_rect = drawn(&base_text, base_text.root);
    let scaled_rect = drawn(&scaled_text, scaled_text.root);
    let bad_rect = drawn(&bad_text, bad_text.root);

    assert!(
        scaled_rect.width > base_rect.width * 1.7 && scaled_rect.height > base_rect.height * 1.7,
        "2x dynamic type scale should double text dimensions: base={base_rect:?}, scaled={scaled_rect:?}"
    );
    assert!(
        (bad_rect.width - base_rect.width).abs() < 0.01,
        "NaN text scale should fall back to 1.0"
    );

    let base_styled = Window::sized(
        StyledText::new([TextRun::new("Styled "), TextRun::new("Runs")]),
        400.0,
        100.0,
    );
    let scaled_styled = Window::sized(
        StyledText::new([TextRun::new("Styled "), TextRun::new("Runs")]).text_scale(1.5),
        400.0,
        100.0,
    );

    assert!(
        drawn(&scaled_styled, scaled_styled.root).height
            > drawn(&base_styled, base_styled.root).height * 1.3
    );

    let value_base = State::new("abc".to_owned());
    let value_scaled = State::new("abc".to_owned());
    let base_field = Window::sized(TextField::new("Hint", value_base), 300.0, 100.0);
    let scaled_field = Window::sized(
        TextField::new("Hint", value_scaled).dynamic_type_scale(2.0),
        300.0,
        100.0,
    );

    assert!(
        drawn(&scaled_field, scaled_field.root).height
            > drawn(&base_field, base_field.root).height * 1.3
    );
}

#[test]
fn rtl_layout_direction_flips_hstack_vstack_zstack_padding_and_frames() {
    // HStack child ordering flips in RTL: first child (30pt) sits at the right edge, second (20pt)
    // sits to its left.
    let rtl_hstack = Window::sized(
        HStack::new()
            .spacing(10.0)
            .child(square().frame(30.0, 20.0))
            .child(square().frame(20.0, 20.0))
            .into_view()
            .layout_direction(LayoutDirection::RightToLeft),
        100.0,
        40.0,
    );

    let hstack_children = rtl_hstack.tree.children(rtl_hstack.root);
    let first_rect = drawn(&rtl_hstack, hstack_children[0]);
    let second_rect = drawn(&rtl_hstack, hstack_children[1]);

    assert_eq!(first_rect.x, 30.0);
    assert_eq!(second_rect.x, 0.0);

    // Baseline-aligned HStack also reverses horizontally in RTL.
    let rtl_baseline = Window::sized(
        HStack::new()
            .alignment(VerticalAlignment::FirstTextBaseline)
            .spacing(10.0)
            .child(square().frame(30.0, 20.0))
            .child(square().frame(20.0, 10.0))
            .into_view()
            .layout_direction(LayoutDirection::RightToLeft),
        100.0,
        40.0,
    );
    let base_children = rtl_baseline.tree.children(rtl_baseline.root);
    assert!(drawn(&rtl_baseline, base_children[0]).x > drawn(&rtl_baseline, base_children[1]).x);

    // Padding flips leading and trailing in RTL: leading=10 sits on the right, trailing=30 on left.
    let rtl_pad = Window::sized(
        square()
            .frame(20.0, 20.0)
            .padding_insets(EdgeInsets {
                top: 5.0,
                leading: 10.0,
                bottom: 0.0,
                trailing: 30.0,
            })
            .layout_direction(LayoutDirection::RightToLeft),
        100.0,
        60.0,
    );
    let inner = rtl_pad.tree.children(rtl_pad.root)[0];
    assert_eq!(drawn(&rtl_pad, inner).x, 30.0);
    assert_eq!(drawn(&rtl_pad, inner).y, 5.0);

    // VStack Leading aligns to the right edge in RTL.
    let rtl_vstack = Window::sized(
        VStack::new()
            .alignment(HorizontalAlignment::Leading)
            .spacing(0.0)
            .child(square().frame(80.0, 10.0))
            .child(square().frame(20.0, 10.0))
            .into_view()
            .layout_direction(LayoutDirection::RightToLeft),
        100.0,
        40.0,
    );
    let v_children = rtl_vstack.tree.children(rtl_vstack.root);
    assert_eq!(drawn(&rtl_vstack, v_children[1]).x, 60.0);

    // ZStack TOP_LEADING aligns to top-right in RTL.
    let rtl_zstack = Window::sized(
        ZStack::new()
            .alignment(Alignment::TOP_LEADING)
            .child(square().frame(100.0, 60.0))
            .child(square().frame(20.0, 10.0))
            .into_view()
            .layout_direction(LayoutDirection::RightToLeft),
        100.0,
        60.0,
    );
    let z_children = rtl_zstack.tree.children(rtl_zstack.root);
    assert_eq!(drawn(&rtl_zstack, z_children[1]).x, 80.0);
    assert_eq!(drawn(&rtl_zstack, z_children[1]).y, 0.0);

    // Reactive direction toggle re-lays out the subtree immediately.
    let dir = State::new(LayoutDirection::LeftToRight);
    let mut reactive = Window::sized(
        HStack::new()
            .spacing(10.0)
            .child(square().frame(30.0, 20.0))
            .child(square().frame(20.0, 20.0))
            .into_view()
            .layout_direction(dir),
        100.0,
        40.0,
    );
    let r_children = reactive.tree.children(reactive.root);
    assert_eq!(drawn(&reactive, r_children[0]).x, 0.0);

    dir.set(LayoutDirection::RightToLeft);
    frame(&mut reactive);
    assert_eq!(drawn(&reactive, r_children[0]).x, 30.0);
    assert_eq!(drawn(&reactive, r_children[1]).x, 0.0);
}

#[test]
fn text_alignment_leading_flips_to_right_edge_under_rtl_layout_direction() {
    let ltr = Window::sized(
        Text::new("Hi")
            .multiline_text_alignment(TextAlignment::Leading)
            .into_view()
            .frame_with(|o| o.width(200.0).alignment(Alignment::TOP_LEADING)),
        200.0,
        40.0,
    );
    let rtl = Window::sized(
        Text::new("Hi")
            .multiline_text_alignment(TextAlignment::Leading)
            .into_view()
            .frame_with(|o| o.width(200.0).alignment(Alignment::TOP_LEADING))
            .layout_direction(LayoutDirection::RightToLeft),
        200.0,
        40.0,
    );

    let ltr_child = ltr.tree.children(ltr.root)[0];
    let rtl_child = rtl.tree.children(rtl.root)[0];

    assert_eq!(drawn(&ltr, ltr_child).x, 0.0);
    assert!(
        drawn(&rtl, rtl_child).x > 100.0,
        "Leading text in an RTL frame aligns to the right edge"
    );
}

#[test]
fn safe_area_padding_and_ignores_safe_area_consume_and_filter_insets_cleanly() {
    let insets = SafeAreaInsets::new(40.0, 12.0, 20.0, 28.0);
    let seen_inside = State::new(SafeAreaInsets::ZERO);

    struct Reader {
        seen: State<SafeAreaInsets>,
    }

    impl elg_ui::Component for Reader {
        fn body(&self) -> impl IntoView {
            let safe = Environment::<SafeAreaInsetsKey>::new();
            let value = safe.get();
            self.seen.set(value);

            square().frame(20.0, 20.0)
        }
    }

    // Top + Leading consumed in RTL (so top=40 and right=28 are padded; bottom=20 and left=12 remain).
    let window = Window::sized(
        Reader { seen: seen_inside }
            .into_view()
            .safe_area_padding(Edges::TOP | Edges::LEADING)
            .layout_direction(LayoutDirection::RightToLeft)
            .safe_area_insets(insets),
        200.0,
        200.0,
    );

    let padded_rect = drawn(&window, window.root);
    let inner_id = window.tree.children(window.root)[0];
    let inner_rect = drawn(&window, inner_id);

    // Width = 20 (child) + 28 (leading = physical right in RTL); Height = 20 + 40 (top).
    assert_eq!(padded_rect.width, 48.0);
    assert_eq!(padded_rect.height, 60.0);
    assert_eq!(inner_rect.x, 0.0);
    assert_eq!(inner_rect.y, 40.0);
    assert_eq!(
        seen_inside.get(),
        SafeAreaInsets::new(0.0, 12.0, 20.0, 0.0),
        "consumed edges are zeroed for descendants so nested safe_area_padding will not double-pad"
    );

    // ignores_safe_area zeroes the chosen edges before a descendant safe_area_padding runs.
    let ignored = Window::sized(
        square()
            .frame(20.0, 20.0)
            .safe_area_padding(Edges::ALL)
            .ignores_safe_area(Edges::TOP | Edges::BOTTOM)
            .safe_area_insets(insets),
        200.0,
        200.0,
    );
    let ignored_rect = drawn(&ignored, ignored.root);
    assert_eq!(ignored_rect.width, 20.0 + 12.0 + 28.0);
    assert_eq!(ignored_rect.height, 20.0);
}

//! Shared-element / matched-geometry transitions across branches, lists, containers, and styles.

mod common;

use common::{Window, square};
use elg_animation::{
    Animation, LayoutAnimationScope, Transition, set_frame_time, take_flush_animation,
    with_animation,
};
use elg_geometry::{Alignment, EdgeInsets, HorizontalAlignment, Point, Rect, VerticalAlignment};
use elg_paint::{Color, ShapeStyle, UnitPoint};
use elg_reactive::{State, end_update};
use elg_render::display::{Command, RectCommand};
use elg_ui::{
    Button, Component, EffectsExt, ElementId, ForEach, HStack, If, ImplicitAnimationExt, IntoView,
    LayoutAnimationExt, MatchedGeometryExt, MatchedGeometryProperties, Namespace, Picker,
    PickerConfiguration, PickerExt, PickerStyle, Rectangle, ScrollPosition, ScrollView, Shape,
    ShapeExt, Spacer, TabView, TabViewConfiguration, TabViewExt, TabViewStyle, Text, TransitionExt,
    VStack, View, ViewExt, ZStack,
};
use std::cell::Cell;
use std::rc::Rc;

fn frame(window: &mut Window) {
    window.frame();

    let scope = LayoutAnimationScope::new(take_flush_animation());

    window.relayout();
    drop(scope);

    end_update();
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.25
}

fn rect_near(a: Rect, b: Rect) -> bool {
    near(a.x, b.x) && near(a.y, b.y) && near(a.width, b.width) && near(a.height, b.height)
}

fn find_matched_elements(window: &Window) -> Vec<ElementId> {
    fn walk(window: &Window, id: ElementId, out: &mut Vec<ElementId>) {
        if window.tree.name(id) == Some("MatchedGeometry") {
            out.push(id);
        }

        for child in window.tree.children(id) {
            walk(window, child, out);
        }
    }

    let mut out = Vec::new();

    walk(window, window.root, &mut out);

    out
}

fn rects_with_color(window: &Window, target: Color) -> Vec<RectCommand> {
    fn collect(commands: &[Command], target: Color, out: &mut Vec<RectCommand>) {
        for command in commands {
            match command {
                Command::Rect(rect) => {
                    if let ShapeStyle::Color(color) = rect.fill
                        && (color.r - target.r).abs() < 0.02
                        && (color.g - target.g).abs() < 0.02
                        && (color.b - target.b).abs() < 0.02
                        && color.a > 0.01
                    {
                        out.push(rect.clone());
                    }
                }
                Command::Layer(layer) => collect(&layer.children, target, out),
                Command::Clip(clip) => collect(&clip.children, target, out),
                Command::Scroll(scroll) => collect(&scroll.children, target, out),
                _ => {}
            }
        }
    }

    let list = window.tree.paint(window.root, 1.0);
    let mut out = Vec::new();

    collect(&list.commands, target, &mut out);

    out
}

fn accent() -> Color {
    Color::new(0.2, 0.5, 0.9, 1.0)
}

#[test]
fn if_branch_handoff_interpolates_frame_position_and_size() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let expanded = State::new(false);
    let mut window = Window::sized(
        ZStack::new().alignment(Alignment::TOP_LEADING).child(
            If::new(
                expanded,
                Rectangle
                    .fill(accent())
                    .frame(120.0, 80.0)
                    .matched_geometry("card", &ns)
                    .transition(Transition::identity())
                    .padding_insets(EdgeInsets {
                        top: 60.0,
                        leading: 100.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            )
            .otherwise(
                Rectangle
                    .fill(accent())
                    .frame(40.0, 20.0)
                    .matched_geometry("card", &ns)
                    .transition(Transition::identity())
                    .padding_insets(EdgeInsets {
                        top: 10.0,
                        leading: 20.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            ),
        ),
        300.0,
        200.0,
    );

    frame(&mut window);

    let start_rect = Rect::new(20.0, 10.0, 40.0, 20.0);
    let end_rect = Rect::new(100.0, 60.0, 120.0, 80.0);
    let initial = *find_matched_elements(&window).last().unwrap();

    assert_eq!(window.tree.frame(initial), Some(start_rect));

    with_animation(Animation::linear(1.0), || expanded.set(true));
    frame(&mut window);

    let arriving = *find_matched_elements(&window).last().unwrap();

    assert_ne!(arriving, initial);
    assert_eq!(window.tree.target_frame(arriving), Some(end_rect));
    assert!(
        rect_near(window.tree.frame(arriving).unwrap(), start_rect),
        "starts at departing rect: {:?}",
        window.tree.frame(arriving)
    );

    set_frame_time(100.5);

    let mid = window.tree.frame(arriving).unwrap();
    let expected_mid = Rect::new(60.0, 35.0, 80.0, 50.0);

    assert!(rect_near(mid, expected_mid), "{mid:?} != {expected_mid:?}");
    assert!(window.tree.paint(window.root, 1.0).animating);

    set_frame_time(101.2);
    assert!(rect_near(window.tree.frame(arriving).unwrap(), end_rect));

    // Drain exiting transition cleanup.
    window.tree.paint(window.root, 1.0);
    frame(&mut window);
    assert!(!window.tree.paint(window.root, 1.0).animating);

    set_frame_time(0.0);
}

#[test]
fn position_only_matching_moves_position_and_keeps_own_size() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let moved = State::new(false);
    let mut window = Window::sized(
        ZStack::new().alignment(Alignment::TOP_LEADING).child(
            If::new(
                moved,
                Rectangle
                    .fill(accent())
                    .frame(80.0, 60.0)
                    .matched_geometry_with("box", &ns, |o| {
                        o.properties(MatchedGeometryProperties::Position)
                            .anchor(UnitPoint::TOP_LEADING)
                    })
                    .padding_insets(EdgeInsets {
                        top: 100.0,
                        leading: 120.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            )
            .otherwise(
                Rectangle
                    .fill(accent())
                    .frame(40.0, 20.0)
                    .matched_geometry_with("box", &ns, |o| {
                        o.properties(MatchedGeometryProperties::Position)
                            .anchor(UnitPoint::TOP_LEADING)
                    })
                    .padding_insets(EdgeInsets {
                        top: 20.0,
                        leading: 20.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            ),
        ),
        300.0,
        200.0,
    );

    frame(&mut window);

    with_animation(Animation::linear(1.0), || moved.set(true));
    frame(&mut window);

    let arriving = *find_matched_elements(&window).last().unwrap();

    // At t=0: top-left matches departing origin (20, 20), size is arriving's own (80, 60).
    assert!(
        rect_near(
            window.tree.frame(arriving).unwrap(),
            Rect::new(20.0, 20.0, 80.0, 60.0)
        ),
        "{:?}",
        window.tree.frame(arriving)
    );

    set_frame_time(100.5);

    // Halfway: position at (70, 60), size stays (80, 60).
    assert!(
        rect_near(
            window.tree.frame(arriving).unwrap(),
            Rect::new(70.0, 60.0, 80.0, 60.0)
        ),
        "{:?}",
        window.tree.frame(arriving)
    );

    set_frame_time(101.2);
    assert!(rect_near(
        window.tree.frame(arriving).unwrap(),
        Rect::new(120.0, 100.0, 80.0, 60.0)
    ));

    set_frame_time(0.0);
}

#[test]
fn size_only_matching_interpolates_size_and_keeps_own_position() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let resized = State::new(false);
    let mut window = Window::sized(
        ZStack::new().alignment(Alignment::TOP_LEADING).child(
            If::new(
                resized,
                Rectangle
                    .fill(accent())
                    .frame(100.0, 80.0)
                    .matched_geometry_with("box", &ns, |o| {
                        o.properties(MatchedGeometryProperties::Size)
                            .anchor(UnitPoint::CENTER)
                    })
                    .padding_insets(EdgeInsets {
                        top: 80.0,
                        leading: 100.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            )
            .otherwise(
                Rectangle
                    .fill(accent())
                    .frame(40.0, 20.0)
                    .matched_geometry_with("box", &ns, |o| {
                        o.properties(MatchedGeometryProperties::Size)
                            .anchor(UnitPoint::CENTER)
                    })
                    .padding_insets(EdgeInsets {
                        top: 10.0,
                        leading: 10.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            ),
        ),
        300.0,
        200.0,
    );

    frame(&mut window);

    with_animation(Animation::linear(1.0), || resized.set(true));
    frame(&mut window);

    let arriving = *find_matched_elements(&window).last().unwrap();
    let target = Rect::new(100.0, 80.0, 100.0, 80.0);

    // At t=0: size is departing (40, 20), centered on target center (150, 120) -> (130, 110).
    let at_start = window.tree.frame(arriving).unwrap();
    assert!(
        rect_near(at_start, Rect::new(130.0, 110.0, 40.0, 20.0)),
        "{at_start:?}"
    );
    assert!(near(at_start.center().x, target.center().x));
    assert!(near(at_start.center().y, target.center().y));

    set_frame_time(100.5);

    let mid = window.tree.frame(arriving).unwrap();
    assert!(
        rect_near(mid, Rect::new(115.0, 95.0, 70.0, 50.0)),
        "{mid:?}"
    );
    assert!(near(mid.center().x, target.center().x));
    assert!(near(mid.center().y, target.center().y));

    set_frame_time(101.2);
    assert!(rect_near(window.tree.frame(arriving).unwrap(), target));

    set_frame_time(0.0);
}

#[test]
fn moving_between_two_separate_containers_interpolates_across_parents() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let in_right = State::new(false);
    // Intentionally mount the destination `If` BEFORE the source `If` to verify effect ordering
    // independence across separate branches.
    let mut window = Window::sized(
        HStack::new()
            .spacing(0.0)
            .alignment(VerticalAlignment::Top)
            .child(
                VStack::new()
                    .spacing(0.0)
                    .child(If::new(
                        in_right,
                        Rectangle
                            .fill(accent())
                            .frame(80.0, 60.0)
                            .matched_geometry("token", &ns),
                    ))
                    .frame(150.0, 150.0),
            )
            .child(
                VStack::new()
                    .spacing(0.0)
                    .child(If::new(
                        move || !in_right.get(),
                        Rectangle
                            .fill(accent())
                            .frame(40.0, 40.0)
                            .matched_geometry("token", &ns),
                    ))
                    .frame(150.0, 150.0),
            ),
        300.0,
        150.0,
    );

    frame(&mut window);

    let left_start = find_matched_elements(&window)[0];
    let from = window.tree.frame(left_start).unwrap();

    assert!(from.x >= 150.0, "initially in second container: {from:?}");

    with_animation(Animation::linear(1.0), || in_right.set(true));
    frame(&mut window);

    let arriving = find_matched_elements(&window)
        .into_iter()
        .find(|id| *id != left_start)
        .expect("destination mounted");
    let to = window.tree.target_frame(arriving).unwrap();

    assert!(to.x < 150.0, "target is in first container: {to:?}");
    assert!(rect_near(window.tree.frame(arriving).unwrap(), from));

    set_frame_time(100.5);

    let mid = window.tree.frame(arriving).unwrap();
    let expected = Rect::new(
        (from.x + to.x) * 0.5,
        (from.y + to.y) * 0.5,
        (from.width + to.width) * 0.5,
        (from.height + to.height) * 0.5,
    );

    assert!(rect_near(mid, expected), "{mid:?} != {expected:?}");

    set_frame_time(0.0);
}

#[test]
fn foreach_item_moving_between_two_lists_glides_across_containers() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let left = State::new(vec![1_i32, 2]);
    let right = State::new(vec![3_i32]);
    let ns_left = ns.clone();
    let ns_right = ns.clone();

    let mut window = Window::sized(
        HStack::new()
            .spacing(20.0)
            .alignment(VerticalAlignment::Top)
            .child(
                VStack::new()
                    .spacing(0.0)
                    .child(ForEach::new(
                        left,
                        |item| *item,
                        move |item| {
                            Rectangle
                                .fill(accent())
                                .frame(50.0, 30.0)
                                .matched_geometry(*item, &ns_left)
                        },
                    ))
                    .frame_with(|o| o.width(100.0).alignment(Alignment::TOP_LEADING)),
            )
            .child(
                VStack::new()
                    .spacing(0.0)
                    .child(ForEach::new(
                        right,
                        |item| *item,
                        move |item| {
                            Rectangle
                                .fill(accent())
                                .frame(90.0, 50.0)
                                .matched_geometry(*item, &ns_right)
                        },
                    ))
                    .frame_with(|o| o.width(120.0).alignment(Alignment::TOP_LEADING)),
            ),
        260.0,
        200.0,
    );

    frame(&mut window);

    // Item 2 starts in left list at y = 30.
    let before_ids = find_matched_elements(&window);
    let item2_before = before_ids
        .iter()
        .copied()
        .find(|id| near(window.tree.frame(*id).unwrap().y, 30.0))
        .expect("item 2 in left list");
    let from = window.tree.frame(item2_before).unwrap();

    assert!(
        rect_near(from, Rect::new(0.0, 30.0, 50.0, 30.0)),
        "{from:?}"
    );

    // Move item 2 from left list to right list.
    with_animation(Animation::linear(1.0), || {
        left.set(vec![1]);
        right.set(vec![3, 2]);
    });
    frame(&mut window);

    let arriving = find_matched_elements(&window)
        .into_iter()
        .find(|id| !before_ids.contains(id))
        .expect("item 2 arrived in right list");
    let to = window.tree.target_frame(arriving).unwrap();

    assert!(
        rect_near(to, Rect::new(120.0, 50.0, 90.0, 50.0)),
        "item 2 target in right list: {to:?}"
    );
    assert!(rect_near(window.tree.frame(arriving).unwrap(), from));

    set_frame_time(100.5);

    let mid = window.tree.frame(arriving).unwrap();

    assert!(
        rect_near(mid, Rect::new(60.0, 40.0, 70.0, 40.0)),
        "mid-flight between lists: {mid:?}"
    );

    set_frame_time(101.2);
    assert!(rect_near(window.tree.frame(arriving).unwrap(), to));

    set_frame_time(0.0);
}

#[test]
fn moving_out_of_and_into_scrolled_and_offset_containers_converts_window_coordinates() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let promoted = State::new(false);
    let scroll_pos = ScrollPosition::new();

    let mut window = Window::sized(
        HStack::new()
            .spacing(0.0)
            .alignment(VerticalAlignment::Top)
            .child(
                ScrollView::new(
                    VStack::new()
                        .spacing(0.0)
                        .child(square().frame(100.0, 80.0))
                        .child(If::new(
                            move || !promoted.get(),
                            Rectangle
                                .fill(accent())
                                .frame(60.0, 40.0)
                                .matched_geometry("hero", &ns),
                        ))
                        .child(square().frame(100.0, 200.0)),
                )
                .position(scroll_pos.clone())
                .frame(100.0, 120.0),
            )
            .child(
                VStack::new()
                    .spacing(0.0)
                    .child(If::new(
                        promoted,
                        Rectangle
                            .fill(accent())
                            .frame(80.0, 60.0)
                            .matched_geometry("hero", &ns),
                    ))
                    .frame_with(|o| {
                        o.width(120.0)
                            .height(120.0)
                            .alignment(Alignment::TOP_LEADING)
                    })
                    .offset(10.0, 15.0),
            ),
        240.0,
        150.0,
    );

    frame(&mut window);

    // Scroll down by 50 points: item laid out at y=80 is visually drawn at y=30 in window space.
    scroll_pos.scroll_to_offset(Point::new(0.0, 50.0), false);
    frame(&mut window);

    let in_scroll = find_matched_elements(&window)[0];
    let shift = window.tree.drawn_shift(in_scroll);
    let local = window.tree.frame(in_scroll).unwrap();
    let window_from = local.translated(shift.x, shift.y);

    assert!(
        near(window_from.y, 30.0),
        "scrolled visual y should be 30: {window_from:?}"
    );

    // Promote from scrolled container into offset container (offset +10, +15).
    with_animation(Animation::linear(1.0), || promoted.set(true));
    frame(&mut window);

    let in_offset = find_matched_elements(&window)
        .into_iter()
        .find(|id| *id != in_scroll)
        .expect("arrived in offset container");
    let offset_shift = window.tree.drawn_shift(in_offset);
    let start_window = window
        .tree
        .frame(in_offset)
        .unwrap()
        .translated(offset_shift.x, offset_shift.y);

    assert!(
        rect_near(start_window, window_from),
        "arriving starts at scrolled visual window rect: {start_window:?} != {window_from:?}"
    );

    set_frame_time(101.2);
    window.tree.paint(window.root, 1.0);
    frame(&mut window);

    let settled_window = window
        .tree
        .frame(in_offset)
        .unwrap()
        .translated(offset_shift.x, offset_shift.y);

    assert!(
        rect_near(settled_window, Rect::new(110.0, 15.0, 80.0, 60.0)),
        "settled window rect includes container offset: {settled_window:?}"
    );

    // Now move back into the scrolled container!
    with_animation(Animation::linear(1.0), || promoted.set(false));
    frame(&mut window);

    let back_in_scroll = find_matched_elements(&window)
        .into_iter()
        .find(|id| *id != in_offset)
        .expect("returned to scroll container");
    let scroll_shift = window.tree.drawn_shift(back_in_scroll);
    let return_start_window = window
        .tree
        .frame(back_in_scroll)
        .unwrap()
        .translated(scroll_shift.x, scroll_shift.y);

    assert!(
        rect_near(return_start_window, settled_window),
        "returning starts at offset container's visual window rect: {return_start_window:?} != {settled_window:?}"
    );

    set_frame_time(0.0);
}

#[test]
fn mid_flight_interruption_retargets_smoothly_without_jumping() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let active = State::new(0_usize);
    let slot = |index: usize, width: f32, ns: &Namespace| {
        ZStack::new()
            .child(Spacer::new().frame(width, 20.0))
            .child(If::new(
                move || active.get() == index,
                Rectangle
                    .fill(accent())
                    .frame(width, 20.0)
                    .matched_geometry("indicator", ns)
                    .transition(Transition::identity()),
            ))
            .into_view()
    };

    let mut window = Window::sized(
        HStack::new()
            .spacing(0.0)
            .child(slot(0, 40.0, &ns))
            .child(slot(1, 60.0, &ns))
            .child(slot(2, 80.0, &ns)),
        200.0,
        40.0,
    );

    frame(&mut window);

    let a_el = find_matched_elements(&window)[0];
    assert!(rect_near(
        window.tree.frame(a_el).unwrap(),
        Rect::new(0.0, 0.0, 40.0, 20.0)
    ));

    // A (0..40) -> B (40..100) over 1.0s.
    with_animation(Animation::linear(1.0), || active.set(1));
    frame(&mut window);

    let b_el = find_matched_elements(&window)
        .into_iter()
        .find(|id| *id != a_el)
        .expect("B mounted");

    // Halfway at t = 100.5: drawn rect is (20, 0, 50, 20).
    set_frame_time(100.5);
    let mid_ab = window.tree.frame(b_el).unwrap();
    assert!(
        rect_near(mid_ab, Rect::new(20.0, 0.0, 50.0, 20.0)),
        "A->B halfway: {mid_ab:?}"
    );

    // Interrupt mid-flight: B -> C (100..180) over 1.0s!
    with_animation(Animation::linear(1.0), || active.set(2));
    frame(&mut window);

    let c_el = find_matched_elements(&window)
        .into_iter()
        .find(|id| *id != a_el && *id != b_el)
        .expect("C mounted");

    // Immediately at t = 100.5: C starts at mid_ab (20, 0, 50, 20) with zero jump!
    let c_start = window.tree.frame(c_el).unwrap();
    assert!(
        rect_near(c_start, mid_ab),
        "C must start from B's mid-flight frame without jumping: {c_start:?} != {mid_ab:?}"
    );

    // Halfway from (20, 0, 50, 20) to (100, 0, 80, 20) at t = 101.0 -> (60, 0, 65, 20).
    set_frame_time(101.0);
    let mid_bc = window.tree.frame(c_el).unwrap();
    assert!(
        rect_near(mid_bc, Rect::new(60.0, 0.0, 65.0, 20.0)),
        "B->C halfway: {mid_bc:?}"
    );

    // Reverse back to A mid-flight at t = 101.0!
    with_animation(Animation::linear(1.0), || active.set(0));
    frame(&mut window);

    let a2_el = find_matched_elements(&window)
        .into_iter()
        .find(|id| *id != a_el && *id != b_el && *id != c_el)
        .expect("A remounted");

    assert!(
        rect_near(window.tree.frame(a2_el).unwrap(), mid_bc),
        "returning to A starts from C's mid-flight frame: {:?}",
        window.tree.frame(a2_el)
    );

    set_frame_time(102.2);
    assert!(rect_near(
        window.tree.frame(a2_el).unwrap(),
        Rect::new(0.0, 0.0, 40.0, 20.0)
    ));

    set_frame_time(0.0);
}

#[test]
fn live_follower_glides_across_sources_and_retargets_mid_flight() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let selected = State::new(0_usize);
    let mut window = Window::sized(
        ZStack::new()
            .alignment(Alignment::TOP_LEADING)
            .child(
                Rectangle
                    .fill(accent())
                    .matched_geometry_with(selected, &ns, |o| o.is_source(false)),
            )
            .child(
                HStack::new()
                    .spacing(10.0)
                    .child(
                        Spacer::new()
                            .frame(40.0, 24.0)
                            .matched_geometry(0_usize, &ns),
                    )
                    .child(
                        Spacer::new()
                            .frame(60.0, 24.0)
                            .matched_geometry(1_usize, &ns),
                    )
                    .child(
                        Spacer::new()
                            .frame(80.0, 24.0)
                            .matched_geometry(2_usize, &ns),
                    ),
            ),
        240.0,
        60.0,
    );

    frame(&mut window);

    // Follower pill starts at source 0: (0, 0, 40, 24).
    let pill = rects_with_color(&window, accent());
    assert_eq!(pill.len(), 1);
    assert!(
        rect_near(pill[0].rect, Rect::new(0.0, 0.0, 40.0, 24.0)),
        "{:?}",
        pill[0].rect
    );

    // Switch 0 -> 1 (x=50, w=60) over 1.0s.
    with_animation(Animation::linear(1.0), || selected.set(1));
    frame(&mut window);

    set_frame_time(100.5);
    let mid_01 = rects_with_color(&window, accent())[0].rect;
    assert!(
        rect_near(mid_01, Rect::new(25.0, 0.0, 50.0, 24.0)),
        "follower halfway 0->1: {mid_01:?}"
    );

    // Interrupt mid-flight: switch 1 -> 2 (x=120, w=80) over 1.0s.
    with_animation(Animation::linear(1.0), || selected.set(2));
    frame(&mut window);

    let start_12 = rects_with_color(&window, accent())[0].rect;
    assert!(
        rect_near(start_12, mid_01),
        "follower retarget starts from mid-flight rect: {start_12:?} != {mid_01:?}"
    );

    set_frame_time(101.0);
    let mid_12 = rects_with_color(&window, accent())[0].rect;
    assert!(
        rect_near(mid_12, Rect::new(72.5, 0.0, 65.0, 24.0)),
        "follower halfway mid->2: {mid_12:?}"
    );

    set_frame_time(102.0);
    let end = rects_with_color(&window, accent())[0].rect;
    assert!(
        rect_near(end, Rect::new(120.0, 0.0, 80.0, 24.0)),
        "follower settled at 2: {end:?}"
    );

    set_frame_time(0.0);
}

#[test]
fn implicit_animation_modifier_and_animates_layout_false_are_respected() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let on = State::new(false);
    let mut window = Window::sized(
        ZStack::new()
            .alignment(Alignment::TOP_LEADING)
            .child(
                If::new(
                    on,
                    Rectangle
                        .fill(accent())
                        .frame(60.0, 30.0)
                        .matched_geometry("implicit", &ns)
                        .padding_insets(EdgeInsets {
                            top: 0.0,
                            leading: 100.0,
                            bottom: 0.0,
                            trailing: 0.0,
                        }),
                )
                .otherwise(
                    Rectangle
                        .fill(accent())
                        .frame(40.0, 30.0)
                        .matched_geometry("implicit", &ns),
                ),
            )
            .animation(Animation::linear(1.0), on),
        200.0,
        60.0,
    );

    frame(&mut window);

    // No `with_animation`: the `.animation(...)` modifier drives the matched transition.
    on.set(true);
    frame(&mut window);

    let arriving = *find_matched_elements(&window).last().unwrap();

    assert!(rect_near(
        window.tree.frame(arriving).unwrap(),
        Rect::new(0.0, 0.0, 40.0, 30.0)
    ));

    set_frame_time(100.5);
    assert!(rect_near(
        window.tree.frame(arriving).unwrap(),
        Rect::new(50.0, 0.0, 50.0, 30.0)
    ));

    // Now verify `.animates_layout(false)` snaps immediately even under `with_animation`.
    let ns2 = Namespace::new();
    let snapped = State::new(false);
    let mut snap_window = Window::sized(
        ZStack::new()
            .alignment(Alignment::TOP_LEADING)
            .child(
                If::new(
                    snapped,
                    Rectangle
                        .fill(accent())
                        .frame(60.0, 30.0)
                        .matched_geometry("snap", &ns2)
                        .padding_insets(EdgeInsets {
                            top: 0.0,
                            leading: 100.0,
                            bottom: 0.0,
                            trailing: 0.0,
                        }),
                )
                .otherwise(
                    Rectangle
                        .fill(accent())
                        .frame(40.0, 30.0)
                        .matched_geometry("snap", &ns2),
                ),
            )
            .animates_layout(false),
        200.0,
        60.0,
    );

    frame(&mut snap_window);
    with_animation(Animation::linear(1.0), || snapped.set(true));
    frame(&mut snap_window);

    let snapped_el = *find_matched_elements(&snap_window).last().unwrap();

    assert!(rect_near(
        snap_window.tree.frame(snapped_el).unwrap(),
        Rect::new(100.0, 0.0, 60.0, 30.0)
    ));

    set_frame_time(0.0);
}

#[test]
fn paint_and_hit_testing_follow_the_interpolated_drawn_frame_while_target_frame_is_destination() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let moved = State::new(false);
    let clicks = Rc::new(Cell::new(0));
    let clicks_dest = clicks.clone();

    let mut window = Window::sized(
        ZStack::new().alignment(Alignment::TOP_LEADING).child(
            If::new(
                moved,
                elg_ui::EventExt::on_click(Rectangle.fill(accent()).frame(40.0, 40.0), move |_| {
                    clicks_dest.set(clicks_dest.get() + 1)
                })
                .matched_geometry("hit", &ns)
                .transition(Transition::identity())
                .padding_insets(EdgeInsets {
                    top: 0.0,
                    leading: 100.0,
                    bottom: 0.0,
                    trailing: 0.0,
                }),
            )
            .otherwise(
                Rectangle
                    .fill(accent())
                    .frame(40.0, 40.0)
                    .matched_geometry("hit", &ns)
                    .transition(Transition::identity()),
            ),
        ),
        200.0,
        60.0,
    );

    frame(&mut window);

    with_animation(Animation::linear(1.0), || moved.set(true));
    frame(&mut window);

    let arriving = *find_matched_elements(&window).last().unwrap();

    assert_eq!(
        window.tree.target_frame(arriving),
        Some(Rect::new(100.0, 0.0, 40.0, 40.0))
    );

    set_frame_time(100.5);

    // Drawn rect at t = 0.5 is (50..90, 0..40).
    let painted = rects_with_color(&window, accent());
    assert!(
        painted
            .iter()
            .any(|r| rect_near(r.rect, Rect::new(50.0, 0.0, 40.0, 40.0))),
        "{painted:?}"
    );

    // Click at target (120, 20) misses because the element is currently drawn at (50..90, 0..40).
    window.click(120.0, 20.0);
    assert_eq!(clicks.get(), 0);

    // Click at mid-flight drawn frame (70, 20) hits!
    window.click(70.0, 20.0);
    assert_eq!(clicks.get(), 1);

    set_frame_time(0.0);
}

struct GlidingTabStyle;

impl TabViewStyle for GlidingTabStyle {
    fn make_body(&self, tabs: TabViewConfiguration) -> View {
        let ns = Namespace::new();
        let selected_index = tabs.clone();
        let pill_ns = ns.clone();
        let buttons: Vec<View> = tabs
            .labels()
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let choose = tabs.clone();

                Button::new(label.clone(), move || choose.select(index))
                    .into_view()
                    .padding_insets(EdgeInsets::symmetric(12.0, 6.0))
                    .matched_geometry(index, &ns)
            })
            .collect();

        let strip = ZStack::new()
            .alignment(Alignment::TOP_LEADING)
            .child(
                Rectangle
                    .fill(accent())
                    .frame_with(|o| o.height(2.0))
                    .matched_geometry_with(
                        move || selected_index.selected().unwrap_or(0),
                        &pill_ns,
                        |o| {
                            o.properties(MatchedGeometryProperties::Frame)
                                .anchor(UnitPoint::BOTTOM)
                                .is_source(false)
                        },
                    ),
            )
            .child(HStack::new().spacing(4.0).children(buttons));

        VStack::new()
            .alignment(HorizontalAlignment::Leading)
            .spacing(0.0)
            .child(strip)
            .child(tabs.content())
            .into_view()
    }
}

#[test]
fn custom_tab_view_style_with_gliding_underline_animates_across_tabs() {
    set_frame_time(100.0);

    let selected = State::new(0_usize);
    let mut window = Window::sized(
        TabView::new(selected)
            .tab(0, Text::new("Home"), Text::new("Home body"))
            .tab(1, Text::new("Settings"), Text::new("Settings body"))
            .into_view()
            .tab_view_style(GlidingTabStyle),
        240.0,
        120.0,
    );

    frame(&mut window);

    let start = rects_with_color(&window, accent())[0].rect;

    with_animation(Animation::linear(1.0), || selected.set(1));
    frame(&mut window);

    set_frame_time(100.5);
    let mid = rects_with_color(&window, accent())[0].rect;

    set_frame_time(101.2);
    let end = rects_with_color(&window, accent())[0].rect;

    assert!(end.x > start.x + 20.0, "moved right: {start:?} -> {end:?}");
    assert!(
        mid.x > start.x && mid.x < end.x,
        "midway x between start and end: {start:?} -> {mid:?} -> {end:?}"
    );
    assert!(
        near(mid.x, (start.x + end.x) * 0.5),
        "linear midpoint: {start:?}, {mid:?}, {end:?}"
    );

    set_frame_time(0.0);
}

struct GlidingPickerStyle;

impl PickerStyle for GlidingPickerStyle {
    fn make_body(&self, picker: PickerConfiguration) -> View {
        let ns = Namespace::new();
        let chosen = picker.clone();
        let pill_ns = ns.clone();
        let segments: Vec<View> = picker
            .labels()
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let choose = picker.clone();

                Button::new(Text::new(label.clone()), move || choose.select(index))
                    .into_view()
                    .padding_insets(EdgeInsets::symmetric(10.0, 6.0))
                    .matched_geometry(index, &ns)
            })
            .collect();

        ZStack::new()
            .alignment(Alignment::TOP_LEADING)
            .child(
                Shape::rounded_rectangle(6.0)
                    .fill(accent())
                    .matched_geometry_with(
                        move || chosen.selected().unwrap_or(0),
                        &pill_ns,
                        |o| o.is_source(false),
                    ),
            )
            .child(HStack::new().spacing(4.0).children(segments))
            .into_view()
    }
}

#[test]
fn custom_picker_style_with_gliding_selection_pill_animates_across_segments() {
    set_frame_time(100.0);

    let choice = State::new(0_i32);
    let mut window = Window::sized(
        Picker::new(choice, [(0, "Day"), (1, "Week"), (2, "Month")])
            .into_view()
            .picker_style(GlidingPickerStyle),
        240.0,
        60.0,
    );

    frame(&mut window);

    let start = rects_with_color(&window, accent())[0].rect;

    with_animation(Animation::linear(1.0), || choice.set(2));
    frame(&mut window);

    set_frame_time(100.5);
    let mid = rects_with_color(&window, accent())[0].rect;

    set_frame_time(101.2);
    let end = rects_with_color(&window, accent())[0].rect;

    assert!(
        end.x > start.x + 40.0,
        "pill moved to Month: {start:?} -> {end:?}"
    );
    assert!(
        near(mid.x, (start.x + end.x) * 0.5),
        "pill halfway: {start:?}, {mid:?}, {end:?}"
    );
    assert!(
        near(mid.width, (start.width + end.width) * 0.5),
        "pill width interpolates: {start:?}, {mid:?}, {end:?}"
    );

    set_frame_time(0.0);
}

#[test]
fn in_place_view_update_preserves_element_and_updates_matched_id_and_options() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let rows = State::new(vec![(1_i32, 0_usize)]);
    let ns_view = ns.clone();
    let mut window = Window::sized(
        ZStack::new()
            .alignment(Alignment::TOP_LEADING)
            .child(ForEach::new(
                rows,
                |(row_id, _)| *row_id,
                move |(_, target_slot)| {
                    Rectangle
                        .fill(accent())
                        .matched_geometry_with(*target_slot, &ns_view, |o| o.is_source(false))
                },
            ))
            .child(
                HStack::new()
                    .spacing(0.0)
                    .child(
                        Spacer::new()
                            .frame(40.0, 20.0)
                            .matched_geometry(0_usize, &ns),
                    )
                    .child(
                        Spacer::new()
                            .frame(80.0, 20.0)
                            .matched_geometry(1_usize, &ns),
                    ),
            ),
        200.0,
        40.0,
    );

    frame(&mut window);

    let follower_before = find_matched_elements(&window)[0];
    let start = rects_with_color(&window, accent())[0].rect;
    assert!(rect_near(start, Rect::new(0.0, 0.0, 40.0, 20.0)));

    // Updating the row's matched ID updates `MatchedGeometryNode` in place without remounting.
    with_animation(Animation::linear(1.0), || rows.set(vec![(1, 1)]));
    frame(&mut window);

    let follower_after = find_matched_elements(&window)[0];
    assert_eq!(
        follower_before, follower_after,
        "MatchedGeometryNode updated in place"
    );

    set_frame_time(100.5);
    let mid = rects_with_color(&window, accent())[0].rect;
    assert!(
        rect_near(mid, Rect::new(20.0, 0.0, 60.0, 20.0)),
        "in-place ID update glides smoothly: {mid:?}"
    );

    set_frame_time(101.2);
    let end = rects_with_color(&window, accent())[0].rect;
    assert!(rect_near(end, Rect::new(40.0, 0.0, 80.0, 20.0)));

    set_frame_time(0.0);
}

#[test]
fn stale_departed_snapshot_does_not_leak_across_unrelated_frames() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let show_a = State::new(true);
    let show_b = State::new(false);
    let mut window = Window::sized(
        ZStack::new()
            .alignment(Alignment::TOP_LEADING)
            .child(If::new(
                show_a,
                Rectangle
                    .fill(accent())
                    .frame(40.0, 20.0)
                    .matched_geometry("ephemeral", &ns),
            ))
            .child(If::new(
                show_b,
                Rectangle
                    .fill(accent())
                    .frame(60.0, 30.0)
                    .matched_geometry("ephemeral", &ns)
                    .padding_insets(EdgeInsets {
                        top: 50.0,
                        leading: 100.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            )),
        200.0,
        120.0,
    );

    frame(&mut window);

    // Frame 1: A departs alone.
    show_a.set(false);
    frame(&mut window);

    // Frame 2 (later update & later time): B arrives under `with_animation`.
    set_frame_time(105.0);
    with_animation(Animation::linear(1.0), || show_b.set(true));
    frame(&mut window);

    let b = find_matched_elements(&window)[0];

    // B should NOT fly from A's stale frame from 5 seconds ago.
    assert!(
        rect_near(
            window.tree.frame(b).unwrap(),
            Rect::new(100.0, 50.0, 60.0, 30.0)
        ),
        "stale snapshot must not trigger handoff: {:?}",
        window.tree.frame(b)
    );

    set_frame_time(0.0);
}

#[derive(Clone, PartialEq)]
struct NamespacedCard {
    label: String,
    seen: Rc<Cell<u64>>,
}

impl Component for NamespacedCard {
    fn same_as(&self, other: &Self) -> bool {
        self.label == other.label
    }

    fn body(&self) -> impl IntoView {
        let ns = Namespace::new();

        self.seen.set(ns.id().hash_value());

        Text::new(self.label.clone())
            .into_view()
            .matched_geometry("card", &ns)
    }
}

trait NamespaceIdExt {
    fn hash_value(self) -> u64;
}

impl NamespaceIdExt for elg_ui::NamespaceId {
    fn hash_value(self) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }
}

#[test]
fn component_namespace_is_preserved_across_in_place_updates() {
    let seen = Rc::new(Cell::new(0_u64));
    let items = State::new(vec![(1_i32, "first".to_owned())]);
    let seen_ref = seen.clone();
    let mut window = Window::sized(
        VStack::new().child(ForEach::new(
            items,
            |(id, _)| *id,
            move |(_, label)| NamespacedCard {
                label: label.clone(),
                seen: seen_ref.clone(),
            },
        )),
        200.0,
        100.0,
    );

    frame(&mut window);
    let first_ns = seen.get();
    assert_ne!(first_ns, 0);

    items.set(vec![(1, "second".to_owned())]);
    frame(&mut window);
    let second_ns = seen.get();

    assert_eq!(
        first_ns, second_ns,
        "Namespace::new() keeps the same namespace across component updates"
    );
}

#[test]
fn live_follower_supports_position_only_and_size_only_modes() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let selected = State::new(0_usize);
    let dot_color = Color::new(0.9, 0.2, 0.2, 1.0);
    let box_color = Color::new(0.2, 0.8, 0.3, 1.0);

    let mut window = Window::sized(
        ZStack::new()
            .alignment(Alignment::TOP_LEADING)
            .child(
                HStack::new()
                    .alignment(VerticalAlignment::Top)
                    .spacing(20.0)
                    .child(
                        Spacer::new()
                            .frame(40.0, 20.0)
                            .matched_geometry(0_usize, &ns),
                    )
                    .child(
                        Spacer::new()
                            .frame(80.0, 40.0)
                            .matched_geometry(1_usize, &ns),
                    ),
            )
            // Position-only follower: keeps its own 10x10 size, tracks source center.
            .child(
                Rectangle
                    .fill(dot_color)
                    .frame(10.0, 10.0)
                    .matched_geometry_with(selected, &ns, |o| {
                        o.properties(MatchedGeometryProperties::Position)
                            .anchor(UnitPoint::CENTER)
                            .is_source(false)
                    }),
            )
            // Size-only follower: stays at its own (10, 60) origin, matches source size.
            .child(
                Rectangle
                    .fill(box_color)
                    .matched_geometry_with(selected, &ns, |o| {
                        o.properties(MatchedGeometryProperties::Size)
                            .anchor(UnitPoint::TOP_LEADING)
                            .is_source(false)
                    })
                    .padding_insets(EdgeInsets {
                        top: 60.0,
                        leading: 10.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            ),
        200.0,
        140.0,
    );

    frame(&mut window);

    // Source 0 is (0, 0, 40, 20), center (20, 10) -> 10x10 dot at (15, 5, 10, 10).
    let dot_0 = rects_with_color(&window, dot_color)[0].rect;
    assert!(
        rect_near(dot_0, Rect::new(15.0, 5.0, 10.0, 10.0)),
        "{dot_0:?}"
    );

    // Size-only follower at (10, 60) has source 0's size (40, 20).
    let box_0 = rects_with_color(&window, box_color)[0].rect;
    assert!(
        rect_near(box_0, Rect::new(10.0, 60.0, 40.0, 20.0)),
        "{box_0:?}"
    );

    // Switch to source 1: (60, 0, 80, 40), center (100, 20) -> dot (95, 15, 10, 10).
    with_animation(Animation::linear(1.0), || selected.set(1));
    frame(&mut window);

    set_frame_time(100.5);

    let dot_mid = rects_with_color(&window, dot_color)[0].rect;
    assert!(
        rect_near(dot_mid, Rect::new(55.0, 10.0, 10.0, 10.0)),
        "position-only follower keeps 10x10 size while moving: {dot_mid:?}"
    );

    let box_mid = rects_with_color(&window, box_color)[0].rect;
    assert!(
        rect_near(box_mid, Rect::new(10.0, 60.0, 60.0, 30.0)),
        "size-only follower keeps (10, 60) origin while resizing: {box_mid:?}"
    );

    set_frame_time(101.2);
    assert!(rect_near(
        rects_with_color(&window, dot_color)[0].rect,
        Rect::new(95.0, 15.0, 10.0, 10.0)
    ));
    assert!(rect_near(
        rects_with_color(&window, box_color)[0].rect,
        Rect::new(10.0, 60.0, 80.0, 40.0)
    ));

    set_frame_time(0.0);
}

#[test]
fn separate_namespaces_do_not_cross_match_same_id() {
    set_frame_time(100.0);

    let ns_a = Namespace::new();
    let ns_b = Namespace::new();
    let switched = State::new(false);

    let mut window = Window::sized(
        ZStack::new().alignment(Alignment::TOP_LEADING).child(
            If::new(
                switched,
                Rectangle
                    .fill(accent())
                    .frame(60.0, 30.0)
                    .matched_geometry("shared", &ns_b)
                    .padding_insets(EdgeInsets {
                        top: 40.0,
                        leading: 100.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            )
            .otherwise(
                Rectangle
                    .fill(accent())
                    .frame(40.0, 20.0)
                    .matched_geometry("shared", &ns_a),
            ),
        ),
        200.0,
        120.0,
    );

    frame(&mut window);

    with_animation(Animation::linear(1.0), || switched.set(true));
    frame(&mut window);

    let arriving = *find_matched_elements(&window).last().unwrap();

    // Different namespaces: destination snaps directly to its own frame without flying from ns_a.
    assert!(
        rect_near(
            window.tree.frame(arriving).unwrap(),
            Rect::new(100.0, 40.0, 60.0, 30.0)
        ),
        "{:?}",
        window.tree.frame(arriving)
    );

    set_frame_time(0.0);
}

#[test]
fn compound_card_to_detail_hero_transition_animates_outer_and_inner_elements() {
    set_frame_time(100.0);

    let ns = Namespace::new();
    let expanded = State::new(false);
    let badge_color = Color::new(0.95, 0.4, 0.1, 1.0);

    let mut window = Window::sized(
        ZStack::new().alignment(Alignment::TOP_LEADING).child(
            If::new(
                expanded,
                VStack::new()
                    .spacing(0.0)
                    .child(Rectangle.fill(badge_color).frame(160.0, 40.0))
                    .child(Spacer::new())
                    .frame(160.0, 120.0)
                    .matched_geometry("hero-card", &ns)
                    .transition(Transition::identity())
                    .padding_insets(EdgeInsets {
                        top: 40.0,
                        leading: 80.0,
                        bottom: 0.0,
                        trailing: 0.0,
                    }),
            )
            .otherwise(
                VStack::new()
                    .spacing(0.0)
                    .child(Rectangle.fill(badge_color).frame(80.0, 20.0))
                    .child(Spacer::new())
                    .frame(80.0, 60.0)
                    .matched_geometry("hero-card", &ns)
                    .transition(Transition::identity()),
            ),
        ),
        300.0,
        200.0,
    );

    frame(&mut window);

    with_animation(Animation::linear(1.0), || expanded.set(true));
    frame(&mut window);

    set_frame_time(100.5);

    let arriving = *find_matched_elements(&window).last().unwrap();
    let card_mid = window.tree.frame(arriving).unwrap();
    assert!(
        rect_near(card_mid, Rect::new(40.0, 20.0, 120.0, 90.0)),
        "outer card mid-flight: {card_mid:?}"
    );

    // Inner banner also interpolates smoothly from (0, 0, 80, 20) to (80, 40, 160, 40).
    let banners = rects_with_color(&window, badge_color);
    assert!(
        banners
            .iter()
            .any(|r| rect_near(r.rect, Rect::new(40.0, 20.0, 120.0, 30.0))),
        "inner banner mid-flight: {banners:?}"
    );

    set_frame_time(0.0);
}

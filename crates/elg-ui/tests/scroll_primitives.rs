//! Integration tests for scroll snapping/paging, sticky/pinned headers, scroll phase and velocity
//! observation, and axis-locked `DragGesture` disambiguation.

mod common;

use common::Window;
use elg_animation::set_frame_time;
use elg_geometry::{Axis, Point, Rect, Size};
use elg_paint::Color;
use elg_platform::{GesturePhase, Modifiers, PointerButton, PointerSource};
use elg_reactive::{State, flush_effects};
use elg_render::display::{Command, Scene};
use elg_ui::{
    Button, DecorationExt, DragAxis, DragGesture, EventExt, ForEach, HStack, ItemKey, LazyHStack,
    LazyVStack, PointerKind, Rectangle, ScrollAxes, ScrollEvent, ScrollExt, ScrollMetrics,
    ScrollPhase, ScrollPosition, ScrollSnapBehavior, ScrollView, Section, ShapeExt, VStack,
    ViewExt, build_frame,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const RED: Color = Color::new(1.0, 0.2, 0.2, 1.0);
const GREEN: Color = Color::new(0.2, 0.8, 0.3, 1.0);
const BLUE: Color = Color::new(0.1, 0.45, 0.95, 1.0);
const YELLOW: Color = Color::new(0.95, 0.8, 0.1, 1.0);
const GRAY: Color = Color::new(0.5, 0.5, 0.5, 1.0);

fn touch_down(window: &mut Window, x: f32, y: f32) {
    window.events.pointer_button_with_source(
        PointerKind::Down,
        Point::new(x, y),
        PointerButton::Left,
        1,
        Modifiers::default(),
        PointerSource::Touch,
    );
}

fn touch_move(window: &mut Window, x: f32, y: f32) {
    window.events.pointer_moved_with_source(
        Point::new(x, y),
        Modifiers::default(),
        PointerSource::Touch,
    );
}

fn touch_up(window: &mut Window, x: f32, y: f32) {
    window.events.pointer_button_with_source(
        PointerKind::Up,
        Point::new(x, y),
        PointerButton::Left,
        1,
        Modifiers::default(),
        PointerSource::Touch,
    );
}

fn scroll_event(
    window: &mut Window,
    at: Point,
    delta: Point,
    precise: bool,
    phase: GesturePhase,
    time: f64,
) -> bool {
    let mut event = ScrollEvent::new(at, delta.x, delta.y);

    event.precise = precise;
    event.phase = phase;
    event.time = time;
    window.events.scroll(event);

    window.events.consumed()
}

fn paint_scene(window: &Window, width: f32, height: f32) -> (Scene, bool) {
    let frame = build_frame(
        &window.tree,
        window.root,
        Size::new(width, height),
        1.0,
        Color::WHITE,
    );

    (frame.scene, frame.animating)
}

fn scroll_offset_in(scene: &Scene) -> Point {
    fn find(commands: &[Command]) -> Option<Point> {
        for cmd in commands {
            match cmd {
                Command::Scroll(scroll) => return Some(scroll.offset),
                Command::Clip(clip) => {
                    if let Some(offset) = find(&clip.children) {
                        return Some(offset);
                    }
                }
                Command::Layer(layer) => {
                    if let Some(offset) = find(&layer.children) {
                        return Some(offset);
                    }
                }
                _ => {}
            }
        }

        None
    }

    find(&scene.commands).unwrap_or_default()
}

/// Finds all drawn rectangles with `color` in window coordinates (applying enclosing `Scroll`
/// offsets), in painter order.
fn rects_of_color(scene: &Scene, color: Color) -> Vec<Rect> {
    fn walk(commands: &[Command], shift: Point, target: Color, out: &mut Vec<Rect>) {
        for cmd in commands {
            match cmd {
                Command::Rect(rect) => {
                    if let elg_paint::ShapeStyle::Color(c) = rect.fill
                        && (c.r - target.r).abs() < 0.01
                        && (c.g - target.g).abs() < 0.01
                        && (c.b - target.b).abs() < 0.01
                    {
                        out.push(rect.rect.translated(shift.x, shift.y));
                    }
                }
                Command::Scroll(scroll) => {
                    let next = Point::new(shift.x - scroll.offset.x, shift.y - scroll.offset.y);

                    walk(&scroll.children, next, target, out);
                }
                Command::Clip(clip) => walk(&clip.children, shift, target, out),
                Command::Layer(layer) => walk(&layer.children, shift, target, out),
                _ => {}
            }
        }
    }

    let mut out = Vec::new();

    walk(&scene.commands, Point::default(), color, &mut out);

    out
}

fn step_until_settled(window: &Window, width: f32, height: f32, start_time: f64) -> (Point, f64) {
    let mut t = start_time;

    for _ in 0..180 {
        t += 1.0 / 60.0;
        set_frame_time(t);

        let (scene, animating) = paint_scene(window, width, height);

        if !animating {
            return (scroll_offset_in(&scene), t);
        }
    }

    let (scene, _) = paint_scene(window, width, height);

    (scroll_offset_in(&scene), t)
}

#[test]
fn paging_snaps_on_touch_release_wheel_notches_and_trackpad_gestures() {
    set_frame_time(0.0);

    let pos = ScrollPosition::new();
    let content = VStack::new()
        .spacing(0.0)
        .child(Rectangle.fill(RED).frame(200.0, 200.0))
        .child(Rectangle.fill(GREEN).frame(200.0, 200.0))
        .child(Rectangle.fill(BLUE).frame(200.0, 200.0))
        .child(Rectangle.fill(YELLOW).frame(200.0, 200.0));
    let mut window = Window::sized(
        ScrollView::new(content)
            .snap_behavior(ScrollSnapBehavior::Paging)
            .position(pos.clone())
            .frame(200.0, 200.0),
        200.0,
        200.0,
    );

    // 1. Small touch drag (40pt < half page) with pause snaps back to page 0.
    set_frame_time(1.00);
    touch_down(&mut window, 100.0, 150.0);
    set_frame_time(1.02);
    touch_move(&mut window, 100.0, 138.0);
    set_frame_time(1.04);
    touch_move(&mut window, 100.0, 98.0);
    set_frame_time(1.20);
    touch_up(&mut window, 100.0, 98.0);

    let (settled, t) = step_until_settled(&window, 200.0, 200.0, 1.20);
    assert!(
        settled.y.abs() < 0.5,
        "small paused drag should snap back to page 0, got {}",
        settled.y
    );

    // 2. Moderate upward touch flick projects onto page 1 (200pt).
    let t = t + 0.5;
    set_frame_time(t);
    touch_down(&mut window, 100.0, 180.0);
    set_frame_time(t + 0.01);
    touch_move(&mut window, 100.0, 168.0);
    set_frame_time(t + 0.04);
    touch_move(&mut window, 100.0, 158.0);
    set_frame_time(t + 0.07);
    touch_up(&mut window, 100.0, 158.0);

    let (settled, t) = step_until_settled(&window, 200.0, 200.0, t + 0.07);
    assert!(
        (settled.y - 200.0).abs() < 1.0,
        "moderate flick should snap to page 1 (200pt), got {}",
        settled.y
    );

    // 3. Discrete mouse wheel notch advances from page 1 to page 2 (400pt).
    let t = t + 0.5;
    set_frame_time(t);
    assert!(scroll_event(
        &mut window,
        Point::new(100.0, 100.0),
        Point::new(0.0, 48.0),
        false,
        GesturePhase::None,
        0.0,
    ));

    let (settled, t) = step_until_settled(&window, 200.0, 200.0, t);
    assert!(
        (settled.y - 400.0).abs() < 1.0,
        "wheel notch forward should advance to page 2 (400pt), got {}",
        settled.y
    );

    // 4. Discrete wheel notch backward returns from page 2 to page 1 (200pt).
    let t = t + 0.5;
    set_frame_time(t);
    assert!(scroll_event(
        &mut window,
        Point::new(100.0, 100.0),
        Point::new(0.0, -48.0),
        false,
        GesturePhase::None,
        0.0,
    ));

    let (settled, t) = step_until_settled(&window, 200.0, 200.0, t);
    assert!(
        (settled.y - 200.0).abs() < 1.0,
        "wheel notch backward should return to page 1 (200pt), got {}",
        settled.y
    );

    // 5. Trackpad phased scroll gesture with release velocity projects onto page 2 (400pt).
    let t = t + 0.5;
    set_frame_time(t);
    assert!(scroll_event(
        &mut window,
        Point::new(100.0, 100.0),
        Point::new(0.0, 8.0),
        true,
        GesturePhase::Began,
        t,
    ));
    set_frame_time(t + 0.03);
    assert!(scroll_event(
        &mut window,
        Point::new(100.0, 100.0),
        Point::new(0.0, 8.0),
        true,
        GesturePhase::Changed,
        t + 0.03,
    ));
    set_frame_time(t + 0.06);
    assert!(scroll_event(
        &mut window,
        Point::new(100.0, 100.0),
        Point::new(0.0, 0.0),
        true,
        GesturePhase::Ended,
        t + 0.06,
    ));

    let (settled, _) = step_until_settled(&window, 200.0, 200.0, t + 0.06);
    assert!(
        (settled.y - 400.0).abs() < 1.0,
        "trackpad gesture should snap to page 2 (400pt), got {}",
        settled.y
    );

    set_frame_time(0.0);
}

#[test]
fn horizontal_paging_and_step_and_custom_snap_behaviors_work() {
    set_frame_time(0.0);

    // Horizontal paging carousel.
    let h_content = HStack::new()
        .spacing(0.0)
        .child(Rectangle.fill(RED).frame(150.0, 100.0))
        .child(Rectangle.fill(GREEN).frame(150.0, 100.0))
        .child(Rectangle.fill(BLUE).frame(150.0, 100.0));
    let mut h_window = Window::sized(
        ScrollView::new(h_content)
            .axes(ScrollAxes::Horizontal)
            .snap_behavior(ScrollSnapBehavior::Paging)
            .frame(150.0, 100.0),
        150.0,
        100.0,
    );

    set_frame_time(1.0);
    // Wheel notch on horizontal-only scroll view converts vertical notch to horizontal page step.
    assert!(scroll_event(
        &mut h_window,
        Point::new(50.0, 50.0),
        Point::new(0.0, 40.0),
        false,
        GesturePhase::None,
        0.0,
    ));
    let (settled, _) = step_until_settled(&h_window, 150.0, 100.0, 1.0);
    assert!(
        (settled.x - 150.0).abs() < 1.0,
        "horizontal paging should snap to 150pt, got {}",
        settled.x
    );

    // Fixed Step(75.0) snapping.
    let mut step_window = Window::sized(
        ScrollView::new(Rectangle.fill(BLUE).frame(100.0, 600.0))
            .snap_behavior(ScrollSnapBehavior::Step(75.0))
            .frame(100.0, 150.0),
        100.0,
        150.0,
    );

    set_frame_time(2.0);
    assert!(scroll_event(
        &mut step_window,
        Point::new(50.0, 50.0),
        Point::new(0.0, 120.0),
        true,
        GesturePhase::None,
        0.0,
    ));
    let (settled, _) = step_until_settled(&step_window, 100.0, 150.0, 2.0);
    assert!(
        (settled.y - 150.0).abs() < 1.0,
        "Step(75) should snap 120pt to 150pt, got {}",
        settled.y
    );

    // Custom snap behavior snapping to multiples of 123pt.
    let seen_projected = Rc::new(Cell::new(0.0_f32));
    let seen_copy = seen_projected.clone();
    let mut custom_window = Window::sized(
        ScrollView::new(Rectangle.fill(BLUE).frame(100.0, 800.0))
            .snap_behavior(ScrollSnapBehavior::custom(move |req| {
                seen_copy.set(req.projected_offset.y);
                let snapped = (req.projected_offset.y / 123.0).round() * 123.0;

                Point::new(0.0, snapped)
            }))
            .frame(100.0, 200.0),
        100.0,
        200.0,
    );

    set_frame_time(3.0);
    assert!(scroll_event(
        &mut custom_window,
        Point::new(50.0, 50.0),
        Point::new(0.0, 100.0),
        true,
        GesturePhase::None,
        0.0,
    ));
    let (settled, _) = step_until_settled(&custom_window, 100.0, 200.0, 3.0);
    assert!((seen_projected.get() - 100.0).abs() < 0.5);
    assert!(
        (settled.y - 123.0).abs() < 1.0,
        "custom snap should land at 123pt, got {}",
        settled.y
    );

    set_frame_time(0.0);
}

#[test]
fn view_aligned_snapping_aligns_to_variable_children_explicit_targets_and_lazy_stacks() {
    set_frame_time(0.0);

    // 1. Variable-height direct children in a VStack: offsets 0, 90, 230, 340.
    let stack = VStack::new()
        .spacing(10.0)
        .child(Rectangle.fill(RED).frame(180.0, 80.0))
        .child(Rectangle.fill(GREEN).frame(180.0, 130.0))
        .child(Rectangle.fill(BLUE).frame(180.0, 100.0))
        .child(Rectangle.fill(YELLOW).frame(180.0, 260.0));
    let mut window = Window::sized(
        ScrollView::new(stack)
            .snap_behavior(ScrollSnapBehavior::ViewAligned)
            .frame(200.0, 200.0),
        200.0,
        200.0,
    );

    set_frame_time(1.0);
    assert!(scroll_event(
        &mut window,
        Point::new(100.0, 100.0),
        Point::new(0.0, 195.0),
        true,
        GesturePhase::None,
        0.0,
    ));
    let (settled, _) = step_until_settled(&window, 200.0, 200.0, 1.0);
    assert!(
        (settled.y - 230.0).abs() < 1.0,
        "expected snap to third child at 230pt, got {}",
        settled.y
    );

    // 2. Explicit `.scroll_target()` markers take precedence over intermediate containers.
    let explicit_content = VStack::new()
        .spacing(0.0)
        .child(Rectangle.fill(GRAY).frame(180.0, 50.0))
        .child(Rectangle.fill(RED).frame(180.0, 100.0).scroll_target())
        .child(Rectangle.fill(GRAY).frame(180.0, 50.0))
        .child(Rectangle.fill(GREEN).frame(180.0, 400.0).scroll_target());
    let mut explicit_window = Window::sized(
        ScrollView::new(explicit_content)
            .snap_behavior(ScrollSnapBehavior::ViewAligned)
            .frame(200.0, 200.0),
        200.0,
        200.0,
    );

    set_frame_time(2.0);
    assert!(scroll_event(
        &mut explicit_window,
        Point::new(100.0, 100.0),
        Point::new(0.0, 180.0),
        true,
        GesturePhase::None,
        0.0,
    ));
    let (settled, _) = step_until_settled(&explicit_window, 200.0, 200.0, 2.0);
    assert!(
        (settled.y - 200.0).abs() < 1.0,
        "expected snap to explicit target at 200pt, got {}",
        settled.y
    );

    // 3. Virtualized LazyVStack with 20 items of 60pt + 0 spacing.
    let items: Vec<i32> = (0..20).collect();
    let lazy = LazyVStack::new(ForEach::new(
        items,
        |item| *item,
        |_| Rectangle.fill(BLUE).frame(180.0, 60.0),
    ))
    .spacing(0.0);
    let mut lazy_window = Window::sized(
        ScrollView::new(lazy)
            .snap_behavior(ScrollSnapBehavior::ViewAligned)
            .frame(200.0, 200.0),
        200.0,
        200.0,
    );

    set_frame_time(3.0);
    assert!(scroll_event(
        &mut lazy_window,
        Point::new(100.0, 100.0),
        Point::new(0.0, 165.0),
        true,
        GesturePhase::None,
        0.0,
    ));
    let (settled, _) = step_until_settled(&lazy_window, 200.0, 200.0, 3.0);
    assert!(
        (settled.y - 180.0).abs() < 1.0,
        "expected LazyVStack snap to item 3 at 180pt, got {}",
        settled.y
    );

    set_frame_time(0.0);
}

#[test]
fn pinned_section_headers_pin_push_out_and_route_hits_at_drawn_position() {
    set_frame_time(0.0);

    let header_clicks = Rc::new(Cell::new(0usize));
    let body_clicks = Rc::new(Cell::new(0usize));
    let hc = header_clicks.clone();
    let bc = body_clicks.clone();
    let pos = ScrollPosition::new();

    // Section A: height 200 (header 40 + 4 rows * 40). Section B: height 200 (header 40 + 160).
    let section_a = Section::new()
        .spacing(0.0)
        .pinned_header(true)
        .header(
            Rectangle
                .fill(RED)
                .frame(200.0, 40.0)
                .on_click(move |_| hc.set(hc.get() + 1)),
        )
        .child(
            Rectangle
                .fill(GRAY)
                .frame(200.0, 160.0)
                .on_click(move |_| bc.set(bc.get() + 1)),
        );
    let section_b = Section::new()
        .spacing(0.0)
        .pinned_header(true)
        .header(Rectangle.fill(GREEN).frame(200.0, 40.0))
        .child(Rectangle.fill(BLUE).frame(200.0, 360.0));
    let content = VStack::new().spacing(0.0).child(section_a).child(section_b);
    let mut window = Window::sized(
        ScrollView::new(content)
            .position(pos.clone())
            .frame(200.0, 200.0),
        200.0,
        200.0,
    );

    // At offset 0: Header A at y=0, Header B at y=200.
    let (scene, _) = paint_scene(&window, 200.0, 200.0);
    assert_eq!(rects_of_color(&scene, RED)[0].y, 0.0);

    // Scroll to y = 80: Header A stays pinned at screen y = 0.
    pos.scroll_to_offset(Point::new(0.0, 80.0), false);
    window.relayout();
    let (scene, _) = paint_scene(&window, 200.0, 200.0);
    let red_rect = rects_of_color(&scene, RED)[0];
    assert!(
        red_rect.y.abs() < 0.5,
        "header A should pin at top edge (y=0), got {}",
        red_rect.y
    );

    // Clicking at screen (100, 20) hits the pinned Header A, NOT the gray body underneath!
    window.click(100.0, 20.0);
    assert_eq!(header_clicks.get(), 1, "click should hit pinned header");
    assert_eq!(
        body_clicks.get(),
        0,
        "body under pinned header must not be clicked"
    );

    // Clicking below the pinned header at (100, 60) hits the gray body.
    window.click(100.0, 60.0);
    assert_eq!(body_clicks.get(), 1);

    // Scroll to y = 180: Section A ends at 200, so Header A (height 40) is pushed up to y = -20
    // while Header B sits right below it at y = 20.
    pos.scroll_to_offset(Point::new(0.0, 180.0), false);
    window.relayout();
    let (scene, _) = paint_scene(&window, 200.0, 200.0);
    let red_rect = rects_of_color(&scene, RED)[0];
    let green_rect = rects_of_color(&scene, GREEN)[0];
    assert!(
        (red_rect.y - (-20.0)).abs() < 0.5,
        "header A should be pushed up to -20pt, got {}",
        red_rect.y
    );
    assert!(
        (green_rect.y - 20.0).abs() < 0.5,
        "header B should sit at 20pt pushing header A out, got {}",
        green_rect.y
    );

    // Scroll to y = 260: Header B is now pinned at y = 0.
    pos.scroll_to_offset(Point::new(0.0, 260.0), false);
    window.relayout();
    let (scene, _) = paint_scene(&window, 200.0, 200.0);
    let green_rect = rects_of_color(&scene, GREEN)[0];
    assert!(
        green_rect.y.abs() < 0.5,
        "header B should pin at y=0, got {}",
        green_rect.y
    );

    set_frame_time(0.0);
}

#[test]
fn horizontal_pinned_section_header_pins_to_leading_edge() {
    set_frame_time(0.0);

    let pos = ScrollPosition::new();
    let sec1 = Section::new()
        .axis(Axis::Horizontal)
        .spacing(0.0)
        .pinned_header(true)
        .header(Rectangle.fill(RED).frame(40.0, 100.0))
        .child(Rectangle.fill(GRAY).frame(200.0, 100.0));
    let sec2 = Section::new()
        .axis(Axis::Horizontal)
        .spacing(0.0)
        .pinned_header(true)
        .header(Rectangle.fill(GREEN).frame(40.0, 100.0))
        .child(Rectangle.fill(BLUE).frame(200.0, 100.0));
    let content = HStack::new().spacing(0.0).child(sec1).child(sec2);
    let window = Window::sized(
        ScrollView::new(content)
            .axes(ScrollAxes::Horizontal)
            .position(pos.clone())
            .frame(200.0, 100.0),
        200.0,
        100.0,
    );

    pos.scroll_to_offset(Point::new(100.0, 0.0), false);
    window.relayout();
    let (scene, _) = paint_scene(&window, 200.0, 100.0);
    assert!(
        rects_of_color(&scene, RED)[0].x.abs() < 0.5,
        "horizontal header should pin at x=0"
    );

    pos.scroll_to_offset(Point::new(220.0, 0.0), false);
    window.relayout();
    let (scene, _) = paint_scene(&window, 200.0, 100.0);
    assert!(
        (rects_of_color(&scene, RED)[0].x - (-20.0)).abs() < 0.5,
        "horizontal header 1 should push out to -20pt"
    );
    assert!(
        (rects_of_color(&scene, GREEN)[0].x - 20.0).abs() < 0.5,
        "horizontal header 2 should push at +20pt"
    );

    set_frame_time(0.0);
}

#[test]
fn lazy_vstack_and_lazy_hstack_pin_headers_across_virtualization_and_route_clicks() {
    set_frame_time(0.0);

    // 40 items of height 40pt each (total 1600pt). Items 0 and 20 are pinned headers.
    let items: Vec<i32> = (0..40).collect();
    let header0_clicks = Rc::new(Cell::new(0usize));
    let hc = header0_clicks.clone();
    let pos = ScrollPosition::new();
    let lazy = LazyVStack::new(ForEach::new(
        items,
        |i| *i,
        move |i| match *i {
            0 => {
                let hc = hc.clone();

                Button::new("Header 0", move || hc.set(hc.get() + 1))
                    .frame(200.0, 40.0)
                    .background(RED)
            }
            20 => Rectangle.fill(GREEN).frame(200.0, 40.0),
            _ => Rectangle.fill(GRAY).frame(200.0, 40.0),
        },
    ))
    .spacing(0.0)
    .pinned_headers(|key| matches!(key, ItemKey::Number(0 | 20)));

    let mut window = Window::sized(
        ScrollView::new(lazy)
            .position(pos.clone())
            .frame(200.0, 200.0),
        200.0,
        200.0,
    );

    // Jump to offset 500pt (far beyond the 100pt half-viewport buffer for item 0 at y=0).
    // Header 0 must remain materialized and pinned at screen y = 0!
    pos.scroll_to_offset(Point::new(0.0, 500.0), false);
    window.relayout();
    let (scene, _) = paint_scene(&window, 200.0, 200.0);
    let red_rects = rects_of_color(&scene, RED);
    assert!(
        !red_rects.is_empty(),
        "active pinned header must stay materialized past buffer"
    );
    assert!(
        red_rects[0].y.abs() < 0.5,
        "header 0 should pin at screen y=0, got {}",
        red_rects[0].y
    );

    // Clicking at screen (100, 20) activates the button inside the pinned header!
    window.click(100.0, 20.0);
    assert_eq!(
        header0_clicks.get(),
        1,
        "clicking pinned header in LazyVStack must invoke its button"
    );

    // Scroll to y = 780: Header 20 starts at 20 * 40 = 800, so Header 0 pushes up to -20pt
    // and Header 20 sits at +20pt.
    pos.scroll_to_offset(Point::new(0.0, 780.0), false);
    window.relayout();
    let (scene, _) = paint_scene(&window, 200.0, 200.0);
    assert!(
        (rects_of_color(&scene, RED)[0].y - (-20.0)).abs() < 0.5,
        "header 0 should push out at -20pt, got {}",
        rects_of_color(&scene, RED)[0].y
    );
    assert!(
        (rects_of_color(&scene, GREEN)[0].y - 20.0).abs() < 0.5,
        "header 20 should sit at 20pt, got {}",
        rects_of_color(&scene, GREEN)[0].y
    );

    // Horizontal LazyHStack pinned header check.
    let h_pos = ScrollPosition::new();
    let h_items: Vec<i32> = (0..20).collect();
    let h_lazy = LazyHStack::new(ForEach::new(
        h_items,
        |i| *i,
        |i| {
            if *i == 0 {
                Rectangle.fill(RED).frame(40.0, 100.0)
            } else {
                Rectangle.fill(GRAY).frame(40.0, 100.0)
            }
        },
    ))
    .spacing(0.0)
    .pinned_headers(|key| *key == ItemKey::Number(0));
    let h_window = Window::sized(
        ScrollView::new(h_lazy)
            .axes(ScrollAxes::Horizontal)
            .position(h_pos.clone())
            .frame(200.0, 100.0),
        200.0,
        100.0,
    );

    h_pos.scroll_to_offset(Point::new(400.0, 0.0), false);
    h_window.relayout();
    let (scene, _) = paint_scene(&h_window, 200.0, 100.0);
    let h_reds = rects_of_color(&scene, RED);
    assert!(!h_reds.is_empty() && h_reds[0].x.abs() < 0.5);

    set_frame_time(0.0);
}

#[test]
fn scroll_phase_and_velocity_report_dragging_coasting_bouncing_and_idle() {
    set_frame_time(0.0);

    let pos = ScrollPosition::new();
    let phases: Rc<RefCell<Vec<(ScrollPhase, ScrollPhase)>>> = Rc::default();
    let metrics_log: Rc<RefCell<Vec<ScrollMetrics>>> = Rc::default();
    let p_log = phases.clone();
    let m_log = metrics_log.clone();
    let mut window = Window::sized(
        ScrollView::new(Rectangle.fill(BLUE).frame(200.0, 600.0))
            .position(pos.clone())
            .on_scroll_phase_change(move |old, new| {
                p_log.borrow_mut().push((old, new));
            })
            .on_scroll_change(move |metrics| {
                m_log.borrow_mut().push(*metrics);
            })
            .frame(200.0, 200.0),
        200.0,
        200.0,
    );

    flush_effects();
    assert_eq!(pos.phase(), ScrollPhase::Idle);
    assert_eq!(pos.velocity(), Point::default());

    // 1. Pull past top edge (overscroll) then release: Idle -> Dragging -> Bouncing -> Idle.
    set_frame_time(1.00);
    touch_down(&mut window, 100.0, 40.0);
    set_frame_time(1.02);
    touch_move(&mut window, 100.0, 52.0);
    set_frame_time(1.04);
    touch_move(&mut window, 100.0, 132.0);
    flush_effects();

    assert_eq!(pos.phase(), ScrollPhase::Dragging);
    assert!(
        pos.visual_offset().y < -15.0,
        "visual_offset should expose negative pull-to-refresh overscroll, got {}",
        pos.visual_offset().y
    );

    set_frame_time(1.15);
    touch_up(&mut window, 100.0, 132.0);
    flush_effects();
    assert_eq!(pos.phase(), ScrollPhase::Bouncing);

    let (_, t) = step_until_settled(&window, 200.0, 200.0, 1.15);
    flush_effects();
    assert_eq!(pos.phase(), ScrollPhase::Idle);
    assert_eq!(pos.velocity(), Point::default());
    assert_eq!(
        *phases.borrow(),
        vec![
            (ScrollPhase::Idle, ScrollPhase::Dragging),
            (ScrollPhase::Dragging, ScrollPhase::Bouncing),
            (ScrollPhase::Bouncing, ScrollPhase::Idle),
        ]
    );

    // 2. Moderate upward flick inside bounds: Idle -> Dragging -> Coasting -> Idle.
    phases.borrow_mut().clear();
    let t = t + 0.5;
    set_frame_time(t);
    touch_down(&mut window, 100.0, 180.0);
    set_frame_time(t + 0.01);
    touch_move(&mut window, 100.0, 168.0);
    set_frame_time(t + 0.04);
    touch_move(&mut window, 100.0, 158.0);
    set_frame_time(t + 0.07);
    touch_up(&mut window, 100.0, 158.0);
    flush_effects();

    assert_eq!(pos.phase(), ScrollPhase::Coasting);
    assert!(
        pos.velocity().y > 50.0,
        "coasting velocity should be positive, got {:?}",
        pos.velocity()
    );

    let (_, t) = step_until_settled(&window, 200.0, 200.0, t + 0.07);
    flush_effects();
    assert_eq!(pos.phase(), ScrollPhase::Idle);
    assert_eq!(
        *phases.borrow(),
        vec![
            (ScrollPhase::Idle, ScrollPhase::Dragging),
            (ScrollPhase::Dragging, ScrollPhase::Coasting),
            (ScrollPhase::Coasting, ScrollPhase::Idle),
        ]
    );

    // 3. Fast upward flick into bottom boundary transitions through all four phases:
    // Idle -> Dragging -> Coasting -> Bouncing -> Idle.
    phases.borrow_mut().clear();
    let t = t + 0.5;
    set_frame_time(t);
    touch_down(&mut window, 100.0, 180.0);
    set_frame_time(t + 0.01);
    touch_move(&mut window, 100.0, 168.0);
    set_frame_time(t + 0.03);
    touch_move(&mut window, 100.0, 120.0);
    set_frame_time(t + 0.04);
    touch_up(&mut window, 100.0, 120.0);
    flush_effects();

    let (_, _) = step_until_settled(&window, 200.0, 200.0, t + 0.04);
    flush_effects();
    assert_eq!(
        *phases.borrow(),
        vec![
            (ScrollPhase::Idle, ScrollPhase::Dragging),
            (ScrollPhase::Dragging, ScrollPhase::Coasting),
            (ScrollPhase::Coasting, ScrollPhase::Bouncing),
            (ScrollPhase::Bouncing, ScrollPhase::Idle),
        ]
    );
    assert!(
        !metrics_log.borrow().is_empty(),
        "on_scroll_change should have observed scroll updates"
    );

    set_frame_time(0.0);
}

#[test]
fn scroll_phase_callback_can_safely_request_programmatic_scroll() {
    set_frame_time(0.0);

    let pos = ScrollPosition::new();
    let pos_for_cb = pos.clone();
    let triggered = Rc::new(Cell::new(false));
    let t_flag = triggered.clone();
    let mut window = Window::sized(
        ScrollView::new(Rectangle.fill(BLUE).frame(200.0, 600.0))
            .position(pos.clone())
            .on_scroll_phase_change(move |old, new| {
                if old == ScrollPhase::Coasting && new == ScrollPhase::Idle && !t_flag.get() {
                    t_flag.set(true);
                    pos_for_cb.scroll_to_offset(Point::new(0.0, 0.0), false);
                }
            })
            .frame(200.0, 200.0),
        200.0,
        200.0,
    );

    set_frame_time(1.0);
    assert!(scroll_event(
        &mut window,
        Point::new(100.0, 100.0),
        Point::new(0.0, 48.0),
        false,
        GesturePhase::None,
        0.0,
    ));

    let (_, _) = step_until_settled(&window, 200.0, 200.0, 1.0);
    assert!(
        triggered.get(),
        "phase callback should have run without panicking"
    );

    window.relayout();
    flush_effects();
    assert_eq!(pos.offset().y, 0.0);

    set_frame_time(0.0);
}

#[test]
fn axis_locked_drag_gesture_disambiguates_against_orthogonal_scroll_view() {
    set_frame_time(0.0);

    // 1. Horizontal DragGesture inside a vertical ScrollView.
    let v_pos = ScrollPosition::new();
    let h_drag_dx = Rc::new(Cell::new(0.0_f32));
    let h_drag_count = Rc::new(Cell::new(0usize));
    let dx_cell = h_drag_dx.clone();
    let count_cell = h_drag_count.clone();

    let swipe_row = Rectangle.fill(RED).frame(200.0, 80.0).recognize(
        DragGesture::new()
            .axis(DragAxis::Horizontal)
            .on_began({
                let count_cell = count_cell.clone();

                move |_| count_cell.set(count_cell.get() + 1)
            })
            .on_changed(move |event| dx_cell.set(event.translation.x)),
    );
    let content = VStack::new()
        .spacing(0.0)
        .child(swipe_row)
        .child(Rectangle.fill(BLUE).frame(200.0, 600.0));
    let mut window = Window::sized(
        ScrollView::new(content)
            .position(v_pos.clone())
            .frame(200.0, 200.0),
        200.0,
        200.0,
    );

    // Vertical touch drag starting on the swipe row fails the horizontal DragGesture and scrolls
    // the enclosing vertical ScrollView!
    set_frame_time(1.0);
    touch_down(&mut window, 100.0, 60.0);
    set_frame_time(1.02);
    touch_move(&mut window, 100.0, 50.0);
    set_frame_time(1.04);
    touch_move(&mut window, 100.0, 15.0);
    // Curving horizontally afterwards must not hijack the active vertical scroll.
    set_frame_time(1.06);
    touch_move(&mut window, 160.0, 15.0);
    set_frame_time(1.20);
    touch_up(&mut window, 160.0, 15.0);
    flush_effects();

    assert_eq!(
        h_drag_count.get(),
        0,
        "orthogonal vertical drag must not activate horizontal DragGesture"
    );
    assert!(
        v_pos.offset().y > 20.0,
        "enclosing vertical ScrollView should scroll, got {}",
        v_pos.offset().y
    );

    // Scroll back to top so swipe_row is visible again.
    v_pos.scroll_to_offset(Point::new(0.0, 0.0), false);
    window.relayout();

    // Horizontal touch drag on swipe_row activates the horizontal DragGesture and does NOT scroll.
    set_frame_time(2.0);
    touch_down(&mut window, 50.0, 40.0);
    set_frame_time(2.02);
    touch_move(&mut window, 60.0, 40.0);
    set_frame_time(2.04);
    touch_move(&mut window, 110.0, 40.0);
    set_frame_time(2.20);
    touch_up(&mut window, 110.0, 40.0);
    flush_effects();

    assert_eq!(h_drag_count.get(), 1, "horizontal drag must recognize");
    assert!((h_drag_dx.get() - 60.0).abs() < 0.5);
    assert_eq!(v_pos.offset().y, 0.0);

    // 2. Vertical DragGesture inside a horizontal ScrollView.
    let h_pos = ScrollPosition::new();
    let v_drag_count = Rc::new(Cell::new(0usize));
    let vc = v_drag_count.clone();
    let v_scrubber = Rectangle.fill(GREEN).frame(200.0, 120.0).recognize(
        DragGesture::new()
            .axis(DragAxis::Vertical)
            .minimum_distance(0.0)
            .on_began(move |_| vc.set(vc.get() + 1)),
    );
    let h_content = HStack::new()
        .spacing(0.0)
        .child(v_scrubber)
        .child(Rectangle.fill(BLUE).frame(600.0, 120.0));
    let mut h_window = Window::sized(
        ScrollView::new(h_content)
            .axes(ScrollAxes::Horizontal)
            .position(h_pos.clone())
            .frame(200.0, 120.0),
        200.0,
        120.0,
    );

    // Even with minimum_distance == 0, Down alone must not trigger before movement direction is known.
    set_frame_time(3.0);
    touch_down(&mut h_window, 120.0, 60.0);
    assert_eq!(v_drag_count.get(), 0);

    // Horizontal movement yields to horizontal ScrollView.
    set_frame_time(3.02);
    touch_move(&mut h_window, 110.0, 60.0);
    set_frame_time(3.04);
    touch_move(&mut h_window, 60.0, 60.0);
    set_frame_time(3.20);
    touch_up(&mut h_window, 60.0, 60.0);
    flush_effects();

    assert_eq!(v_drag_count.get(), 0);
    assert!(h_pos.offset().x > 30.0);

    // Vertical movement activates vertical DragGesture.
    h_pos.scroll_to_offset(Point::new(0.0, 0.0), false);
    h_window.relayout();
    set_frame_time(4.0);
    touch_down(&mut h_window, 100.0, 40.0);
    set_frame_time(4.02);
    touch_move(&mut h_window, 100.0, 55.0);
    set_frame_time(4.04);
    touch_up(&mut h_window, 100.0, 55.0);
    flush_effects();

    assert_eq!(v_drag_count.get(), 1);
    assert_eq!(h_pos.offset().x, 0.0);

    set_frame_time(0.0);
}

#[test]
fn section_updates_pinned_header_state_in_place() {
    set_frame_time(0.0);

    let _scope = elg_reactive::Scope::new();
    let pinned = State::new(false);
    let pos = ScrollPosition::new();
    let view = ScrollView::new(
        VStack::new()
            .spacing(0.0)
            .child(
                Section::new()
                    .spacing(0.0)
                    .pinned_header(pinned)
                    .header(Rectangle.fill(RED).frame(200.0, 40.0))
                    .child(Rectangle.fill(GRAY).frame(200.0, 260.0)),
            )
            .child(Rectangle.fill(BLUE).frame(200.0, 200.0)),
    )
    .position(pos.clone())
    .frame(200.0, 200.0);

    let mut window = Window::sized(view, 200.0, 200.0);

    pos.scroll_to_offset(Point::new(0.0, 100.0), false);
    window.relayout();
    let (scene, _) = paint_scene(&window, 200.0, 200.0);
    assert!(
        (rects_of_color(&scene, RED)[0].y - (-100.0)).abs() < 0.5,
        "unpinned header scrolls off to -100pt"
    );

    pinned.set(true);
    window.frame();
    window.relayout();
    let (scene, _) = paint_scene(&window, 200.0, 200.0);
    assert!(
        rects_of_color(&scene, RED)[0].y.abs() < 0.5,
        "toggling pinned_header true pins header at 0pt, got {}",
        rects_of_color(&scene, RED)[0].y
    );

    // Also verify `Section::update` in place via `ForEach` when `pinned_header` changes.
    let items = State::new(vec![(1, false)]);
    let pos2 = ScrollPosition::new();
    let view2 = ScrollView::new(
        VStack::new()
            .spacing(0.0)
            .child(ForEach::new(
                items,
                |(id, _)| *id,
                |&(_, is_pinned)| {
                    Section::new()
                        .spacing(0.0)
                        .pinned_header(is_pinned)
                        .header(Rectangle.fill(RED).frame(200.0, 40.0))
                        .child(Rectangle.fill(GRAY).frame(200.0, 260.0))
                },
            ))
            .child(Rectangle.fill(BLUE).frame(200.0, 200.0)),
    )
    .position(pos2.clone())
    .frame(200.0, 200.0);

    let mut window2 = Window::sized(view2, 200.0, 200.0);

    pos2.scroll_to_offset(Point::new(0.0, 100.0), false);
    window2.relayout();
    let (scene, _) = paint_scene(&window2, 200.0, 200.0);
    assert!((rects_of_color(&scene, RED)[0].y - (-100.0)).abs() < 0.5);

    items.set(vec![(1, true)]);
    window2.frame();
    window2.relayout();
    let (scene, _) = paint_scene(&window2, 200.0, 200.0);
    assert!(
        rects_of_color(&scene, RED)[0].y.abs() < 0.5,
        "ForEach in-place Section::update should pin header at 0pt, got {}",
        rects_of_color(&scene, RED)[0].y
    );

    set_frame_time(0.0);
}

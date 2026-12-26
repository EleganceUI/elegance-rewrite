//! In-app drag and drop (`draggable` and `drop_destination`): mouse slop and touch long-press
//! activation, floating previews, scrolled containers, typed routing, validation, cancellation,
//! and in-place view updates.

mod common;

use common::{Clock, Window, square};
use elg_animation::set_frame_time;
use elg_geometry::{Alignment, Point};
use elg_paint::Color;
use elg_platform::{Key, Modifiers, PointerButton, PointerSource};
use elg_reactive::{State, flush_effects};
use elg_ui::{
    Button, DragActivation, DragOutcome, DraggableExt, DropDestinationExt, EventExt, ForEach,
    HStack, If, IntoView, KeyEvent, KeyKind, PointerKind, PointerStyle, Prop, Rectangle,
    ScrollPosition, ScrollView, ShapeExt, VStack, ViewExt, ZStack, window_layer,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const RED: Color = Color::new(1.0, 0.2, 0.2, 1.0);
const BLUE: Color = Color::new(0.1, 0.4, 0.9, 1.0);
const GREEN: Color = Color::new(0.1, 0.7, 0.3, 1.0);
const WHITE: Color = Color::new(1.0, 1.0, 1.0, 1.0);

type Log = Rc<RefCell<Vec<String>>>;

fn push(log: &Log, message: impl Into<String>) {
    log.borrow_mut().push(message.into());
}

fn layered(view: impl IntoView, width: f32, height: f32) -> Window {
    Window::sized(
        window_layer(
            ZStack::new()
                .alignment(Alignment::TOP_LEADING)
                .child(Rectangle.fill(WHITE))
                .child(view.into_view()),
        ),
        width,
        height,
    )
}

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

fn layer_children_count(window: &Window) -> usize {
    window.tree.children(window.root).len()
}

#[test]
fn mouse_drag_activates_after_slop_and_delivers_typed_payload_with_local_coordinates() {
    let log = Log::default();
    let dragging = State::new(false);
    let targeted = State::new(false);

    let source = Rectangle
        .fill(BLUE)
        .frame(80.0, 80.0)
        .draggable_with("card-42".to_owned(), {
            let log = log.clone();
            let end_log = log.clone();

            move |o| {
                o.dragging(dragging)
                    .on_begin(move || push(&log, "begin"))
                    .on_end(move |outcome| push(&end_log, format!("end:{outcome:?}")))
            }
        });

    let destination = Rectangle
        .fill(GREEN)
        .frame(80.0, 80.0)
        .drop_destination_with(
            {
                let log = log.clone();

                move |payload: String, at| {
                    push(&log, format!("drop:{payload}@{:.0},{:.0}", at.x, at.y));

                    true
                }
            },
            {
                let targeted_log = log.clone();
                let move_log = log.clone();

                move |o| {
                    o.is_targeted(targeted)
                        .on_targeted(move |on| push(&targeted_log, format!("targeted:{on}")))
                        .on_move(move |payload, at| {
                            push(&move_log, format!("move:{payload}@{:.0},{:.0}", at.x, at.y));
                        })
                }
            },
        );

    let content = HStack::new().spacing(20.0).child(source).child(destination);
    let mut window = layered(content, 200.0, 100.0);

    // Press and move within slop (4pt): drag does not start yet.
    window.move_to(20.0, 20.0);
    window.down(20.0, 20.0);
    window.move_to(22.0, 21.0);
    window.frame();

    assert!(!dragging.get());
    assert!(log.borrow().is_empty());

    // Move past slop, still over source (not a destination).
    window.move_to(40.0, 20.0);
    window.frame();

    assert!(dragging.get());
    assert!(!targeted.get());
    assert_eq!(window.events.pointer_style(), PointerStyle::NotAllowed);

    // Move onto destination at (100, 0)..(180, 80), pointer at (125, 35) -> local (25, 35).
    window.move_to(125.0, 35.0);
    window.frame();

    assert!(targeted.get());
    assert_eq!(window.events.pointer_style(), PointerStyle::Move);

    // Release to drop at (130, 40) -> local (30, 40).
    window.up(130.0, 40.0);
    window.frame();

    assert!(!dragging.get());
    assert!(!targeted.get());
    assert_eq!(
        *log.borrow(),
        [
            "begin",
            "targeted:true",
            "move:card-42@25,35",
            "targeted:false",
            "drop:card-42@30,40",
            "end:Dropped",
        ]
    );
}

#[test]
fn mouse_click_inside_draggable_still_clicks_while_dragging_cancels_the_click() {
    let clicks = Rc::new(Cell::new(0u32));
    let button_clicks = Rc::new(Cell::new(0u32));
    let drops = Rc::new(Cell::new(0u32));
    let source = VStack::new()
        .spacing(0.0)
        .child(
            Button::new("Click", {
                let button_clicks = button_clicks.clone();

                move || button_clicks.set(button_clicks.get() + 1)
            })
            .frame(60.0, 30.0),
        )
        .child(Rectangle.fill(BLUE).frame(60.0, 30.0).on_click({
            let clicks = clicks.clone();

            move |_| clicks.set(clicks.get() + 1)
        }))
        .draggable(1_u32);
    let target = Rectangle.fill(GREEN).frame(60.0, 60.0).drop_destination({
        let drops = drops.clone();

        move |_: u32, _| {
            drops.set(drops.get() + 1);

            true
        }
    });
    let mut window = layered(
        HStack::new().spacing(20.0).child(source).child(target),
        200.0,
        100.0,
    );

    // Short clicks on both Button and on_click fire without dragging.
    window.click(30.0, 15.0);
    window.click(30.0, 45.0);
    window.frame();

    assert_eq!((button_clicks.get(), clicks.get(), drops.get()), (1, 1, 0));

    // Drag across from Button and from on_click: cancels clicks and delivers drops.
    for y in [15.0, 45.0] {
        window.move_to(30.0, y);
        window.down(30.0, y);
        window.move_to(100.0, 30.0);
        window.up(100.0, 30.0);
        window.frame();
    }

    assert_eq!((button_clicks.get(), clicks.get(), drops.get()), (1, 1, 2));
}

#[test]
fn touch_drag_requires_long_press_and_does_not_hijack_scroll_view() {
    set_frame_time(0.0);

    let clock = Clock::start();
    let pos = ScrollPosition::new();
    let dragging = State::new(false);
    let dropped = Rc::new(Cell::new(None));

    let list = VStack::new()
        .spacing(0.0)
        .child(
            Rectangle
                .fill(BLUE)
                .frame(100.0, 80.0)
                .draggable_with(99_u32, move |o| o.dragging(dragging).hold_duration(0.35)),
        )
        .child(Rectangle.fill(RED).frame(100.0, 500.0));

    let destination = Rectangle.fill(GREEN).frame(100.0, 200.0).drop_destination({
        let dropped = dropped.clone();

        move |value: u32, _| {
            dropped.set(Some(value));

            true
        }
    });

    let layout = HStack::new()
        .spacing(0.0)
        .child(
            ScrollView::new(list)
                .position(pos.clone())
                .frame(100.0, 200.0),
        )
        .child(destination);

    let mut window = layered(layout, 200.0, 200.0);

    // Quick finger swipe vertically scrolls the ScrollView instead of starting a drag.
    set_frame_time(1.0);
    touch_down(&mut window, 50.0, 60.0);
    clock.advance(0.03);
    set_frame_time(1.03);
    touch_move(&mut window, 50.0, 50.0);
    clock.advance(0.03);
    set_frame_time(1.06);
    touch_move(&mut window, 50.0, 10.0);
    clock.advance(0.04);
    set_frame_time(1.10);
    touch_up(&mut window, 50.0, 10.0);
    window.frame();
    flush_effects();

    assert!(!dragging.get());
    assert_eq!(dropped.get(), None);
    assert!(
        pos.offset().y > 20.0,
        "expected touch swipe to scroll, got {}",
        pos.offset().y
    );

    // Scroll back to top, then hold still for hold_duration -> drag activates and drops on target.
    pos.scroll_to_top(false);
    window.relayout();
    window.frame();
    let before_scroll = pos.offset().y;

    touch_down(&mut window, 50.0, 40.0);
    assert!(window.events.next_deadline().is_some());

    clock.advance(0.20);
    window.events.tick();
    window.frame();
    assert!(!dragging.get(), "should not activate before hold_duration");

    clock.advance(0.20);
    window.events.tick();
    window.frame();
    assert!(dragging.get(), "should activate after hold_duration");

    // Dragging vertically and across does not scroll; drops on destination.
    touch_move(&mut window, 50.0, 120.0);
    touch_move(&mut window, 150.0, 100.0);
    touch_up(&mut window, 150.0, 100.0);
    window.frame();

    assert!(!dragging.get());
    assert_eq!(dropped.get(), Some(99));
    assert!((pos.offset().y - before_scroll).abs() < 1.0);

    set_frame_time(0.0);
}

#[test]
fn configurable_activation_policies_support_immediate_touch_and_long_press_mouse() {
    let clock = Clock::start();
    let immediate_drops = Rc::new(Cell::new(0u32));
    let long_press_drops = Rc::new(Cell::new(0u32));

    let immediate_source = Rectangle
        .fill(BLUE)
        .frame(50.0, 50.0)
        .draggable_with(1_u32, |o| o.activation(DragActivation::Immediate));
    let long_press_source = Rectangle
        .fill(RED)
        .frame(50.0, 50.0)
        .draggable_with(2_u32, |o| {
            o.activation(DragActivation::LongPress).hold_duration(0.2)
        });
    let dest = Rectangle.fill(GREEN).frame(80.0, 80.0).drop_destination({
        let i = immediate_drops.clone();
        let l = long_press_drops.clone();

        move |v: u32, _| {
            if v == 1 {
                i.set(i.get() + 1);
            } else {
                l.set(l.get() + 1);
            }

            true
        }
    });

    let mut window = layered(
        HStack::new()
            .spacing(10.0)
            .child(immediate_source)
            .child(long_press_source)
            .child(dest),
        220.0,
        100.0,
    );

    // Immediate activation starts on touch without waiting for hold.
    touch_down(&mut window, 25.0, 25.0);
    touch_move(&mut window, 150.0, 25.0);
    touch_up(&mut window, 150.0, 25.0);
    window.frame();

    assert_eq!(immediate_drops.get(), 1);

    // LongPress activation does not start on immediate mouse drag.
    window.move_to(85.0, 25.0);
    window.down(85.0, 25.0);
    window.move_to(150.0, 25.0);
    window.up(150.0, 25.0);
    window.frame();

    assert_eq!(long_press_drops.get(), 0);

    // Holding mouse still for hold_duration activates LongPress drag.
    window.move_to(85.0, 25.0);
    window.down(85.0, 25.0);
    clock.advance(0.25);
    window.events.tick();
    window.move_to(150.0, 25.0);
    window.up(150.0, 25.0);
    window.frame();

    assert_eq!(long_press_drops.get(), 1);
}

#[test]
fn cross_container_drag_into_scrolled_scroll_view_uses_drawn_local_coordinates() {
    let pos = ScrollPosition::new();
    let dropped = Rc::new(RefCell::new(Vec::<(usize, Point)>::new()));
    let targeted_second = State::new(false);

    let source = Rectangle.fill(BLUE).frame(60.0, 60.0).draggable(7_usize);

    let mut column = VStack::new().spacing(0.0);
    for index in 0..4_usize {
        let dropped = dropped.clone();
        let row = Rectangle
            .fill(if index % 2 == 0 { GREEN } else { RED })
            .frame(100.0, 80.0)
            .drop_destination_with(
                move |value: usize, at| {
                    dropped.borrow_mut().push((index * 100 + value, at));

                    true
                },
                move |o| {
                    if index == 2 {
                        o.is_targeted(targeted_second)
                    } else {
                        o
                    }
                },
            );

        column = column.child(row);
    }

    let scroll = ScrollView::new(column)
        .position(pos.clone())
        .frame(100.0, 120.0);
    let mut window = layered(
        HStack::new().spacing(20.0).child(source).child(scroll),
        220.0,
        160.0,
    );

    // Scroll down by 140pt:
    // Row 0: y 0..80 -> drawn -140..-60 (clipped)
    // Row 1: y 80..160 -> drawn -60..20 (visible 0..20)
    // Row 2: y 160..240 -> drawn 20..100 (visible 20..100)
    pos.scroll_to_offset(Point::new(0.0, 140.0), false);
    window.relayout();
    window.frame();

    // Drag from source (x=0..60, vertically centered at y=30..90) onto row 2 inside ScrollView
    // (x=80..180, drawn y=20..100). Pointer at (110, 55) -> local (110 - 80, 55 - 20) = (30, 35).
    window.move_to(20.0, 50.0);
    window.down(20.0, 50.0);
    window.move_to(110.0, 55.0);
    window.frame();

    assert!(targeted_second.get());

    window.up(110.0, 55.0);
    window.frame();

    assert!(!targeted_second.get());
    assert_eq!(*dropped.borrow(), [(207, Point::new(30.0, 35.0))]);
}

#[test]
fn typed_destinations_match_only_their_payload_type_and_multiple_types_coexist() {
    let log = Log::default();
    let num_source = Rectangle.fill(BLUE).frame(40.0, 40.0).draggable(42_u32);
    let str_source = Rectangle
        .fill(RED)
        .frame(40.0, 40.0)
        .draggable("hi".to_owned());
    let float_source = Rectangle
        .fill(GREEN)
        .frame(40.0, 40.0)
        .draggable_with(3.5_f64, {
            let log = log.clone();

            move |o| o.on_end(move |outcome| push(&log, format!("float:{outcome:?}")))
        });

    let dual_target = Rectangle
        .fill(GREEN)
        .frame(60.0, 60.0)
        .drop_destination({
            let log = log.clone();

            move |v: u32, _| {
                push(&log, format!("u32:{v}"));

                true
            }
        })
        .drop_destination({
            let log = log.clone();

            move |v: String, _| {
                push(&log, format!("str:{v}"));

                true
            }
        });

    let mut window = layered(
        HStack::new()
            .spacing(10.0)
            .child(num_source)
            .child(str_source)
            .child(float_source)
            .child(dual_target),
        260.0,
        80.0,
    );

    // Drag u32 (at x=20) to dual_target (at x=180).
    window.move_to(20.0, 20.0);
    window.down(20.0, 20.0);
    window.move_to(180.0, 20.0);
    window.up(180.0, 20.0);
    window.frame();

    // Drag String (at x=70) to dual_target (at x=180).
    window.move_to(70.0, 20.0);
    window.down(70.0, 20.0);
    window.move_to(180.0, 20.0);
    window.up(180.0, 20.0);
    window.frame();

    // Drag f64 (at x=120) to dual_target (at x=180): neither destination matches.
    window.move_to(120.0, 20.0);
    window.down(120.0, 20.0);
    window.move_to(180.0, 20.0);
    window.up(180.0, 20.0);
    window.frame();

    assert_eq!(*log.borrow(), ["u32:42", "str:hi", "float:Missed"]);
}

#[test]
fn nested_destinations_respect_validate_and_fall_back_when_rejected() {
    let log = Log::default();
    let inner_accepts_drop = Rc::new(Cell::new(true));

    let src_valid = Rectangle.fill(BLUE).frame(40.0, 40.0).draggable(10_i32);
    let src_invalid = Rectangle.fill(RED).frame(40.0, 40.0).draggable(-5_i32);

    let inner = Rectangle
        .fill(GREEN)
        .frame(50.0, 50.0)
        .drop_destination_with(
            {
                let log = log.clone();
                let accept = inner_accepts_drop.clone();

                move |v: i32, _| {
                    let ok = accept.get();
                    push(&log, format!("inner_drop:{v}:{ok}"));

                    ok
                }
            },
            {
                let log = log.clone();

                move |o| {
                    o.validate(|v, _| *v > 0)
                        .on_targeted(move |on| push(&log, format!("inner_target:{on}")))
                }
            },
        );

    let outer = ZStack::new()
        .alignment(Alignment::TOP_LEADING)
        .child(Rectangle.fill(BLUE).frame(100.0, 100.0))
        .child(inner)
        .drop_destination_with(
            {
                let log = log.clone();

                move |v: i32, _| {
                    push(&log, format!("outer_drop:{v}"));

                    true
                }
            },
            {
                let log = log.clone();

                move |o| o.on_targeted(move |on| push(&log, format!("outer_target:{on}")))
            },
        );

    let mut window = layered(
        HStack::new()
            .alignment(elg_geometry::VerticalAlignment::Top)
            .spacing(10.0)
            .child(src_valid)
            .child(src_invalid)
            .child(outer),
        240.0,
        120.0,
    );

    // 1. Positive payload moves over inner (110, 20) -> outer (175, 75) -> back to inner (110, 20) -> drops on inner.
    window.move_to(20.0, 20.0);
    window.down(20.0, 20.0);
    window.move_to(115.0, 20.0);
    window.move_to(175.0, 75.0);
    window.move_to(115.0, 20.0);
    window.up(115.0, 20.0);
    window.frame();

    assert_eq!(
        *log.borrow(),
        [
            "inner_target:true",
            "inner_target:false",
            "outer_target:true",
            "outer_target:false",
            "inner_target:true",
            "inner_target:false",
            "inner_drop:10:true",
        ]
    );
    log.borrow_mut().clear();

    // 2. Negative payload fails inner validate -> outer is targeted and gets the drop.
    window.move_to(70.0, 20.0);
    window.down(70.0, 20.0);
    window.move_to(115.0, 20.0);
    window.up(115.0, 20.0);
    window.frame();

    assert_eq!(
        *log.borrow(),
        ["outer_target:true", "outer_target:false", "outer_drop:-5"]
    );
    log.borrow_mut().clear();

    // 3. Positive payload passes inner validate, but inner on_drop returns false -> falls back to outer.
    inner_accepts_drop.set(false);
    window.move_to(20.0, 20.0);
    window.down(20.0, 20.0);
    window.move_to(115.0, 20.0);
    window.up(115.0, 20.0);
    window.frame();

    assert_eq!(
        *log.borrow(),
        [
            "inner_target:true",
            "inner_target:false",
            "inner_drop:10:false",
            "outer_drop:10",
        ]
    );
}

#[test]
fn drag_preview_floats_at_pointer_and_never_steals_hit_testing() {
    let targeted = State::new(false);
    let dropped = Rc::new(Cell::new(false));

    let source = Rectangle
        .fill(BLUE)
        .frame(60.0, 60.0)
        .draggable_with(1_u32, |o| {
            o.preview(|| Rectangle.fill(RED).frame(40.0, 20.0))
                .preview_offset(Point::new(10.0, 5.0))
        });
    let dest = Rectangle
        .fill(GREEN)
        .frame(80.0, 80.0)
        .drop_destination_with(
            {
                let dropped = dropped.clone();

                move |_: u32, _| {
                    dropped.set(true);

                    true
                }
            },
            move |o| o.is_targeted(targeted),
        );

    let mut window = layered(
        HStack::new().spacing(20.0).child(source).child(dest),
        200.0,
        100.0,
    );

    assert_eq!(layer_children_count(&window), 1);

    // Start dragging over source.
    window.move_to(20.0, 20.0);
    window.down(20.0, 20.0);
    window.move_to(40.0, 30.0);
    window.relayout();
    window.frame();

    assert_eq!(layer_children_count(&window), 2);
    let preview_frame = window.floats_at();
    assert_eq!(preview_frame.x, 50.0);
    assert_eq!(preview_frame.y, 35.0);
    assert_eq!(preview_frame.width, 40.0);
    assert_eq!(preview_frame.height, 20.0);

    // Move directly over destination at (110, 40): preview moves to (120, 45) and does NOT block hit testing.
    window.move_to(110.0, 40.0);
    window.relayout();
    window.frame();

    let moved_frame = window.floats_at();
    assert_eq!(moved_frame.x, 120.0);
    assert_eq!(moved_frame.y, 45.0);
    assert!(targeted.get());

    // Dropping removes the preview cleanly.
    window.up(110.0, 40.0);
    window.relayout();
    window.frame();

    assert!(dropped.get());
    assert_eq!(layer_children_count(&window), 1);
}

#[test]
fn escape_key_and_pointer_cancel_cancel_active_drag_cleanly() {
    let outcomes = Rc::new(RefCell::new(Vec::<DragOutcome>::new()));
    let drops = Rc::new(Cell::new(0u32));
    let dragging = State::new(false);
    let targeted = State::new(false);

    let source = Rectangle
        .fill(BLUE)
        .frame(60.0, 60.0)
        .draggable_with(5_u32, {
            let outcomes = outcomes.clone();

            move |o| {
                o.dragging(dragging)
                    .preview(|| Rectangle.fill(RED).frame(20.0, 20.0))
                    .on_end(move |outcome| outcomes.borrow_mut().push(outcome))
            }
        });
    let dest = Rectangle
        .fill(GREEN)
        .frame(80.0, 80.0)
        .drop_destination_with(
            {
                let drops = drops.clone();

                move |_: u32, _| {
                    drops.set(drops.get() + 1);

                    true
                }
            },
            move |o| o.is_targeted(targeted),
        );

    let mut window = layered(
        HStack::new().spacing(20.0).child(source).child(dest),
        200.0,
        100.0,
    );

    // 1. Escape cancels active drag and suppresses subsequent move/up from the held button.
    window.move_to(20.0, 20.0);
    window.down(20.0, 20.0);
    window.move_to(110.0, 30.0);
    window.relayout();
    window.frame();

    assert!(dragging.get());
    assert!(targeted.get());
    assert_eq!(layer_children_count(&window), 2);

    window.events.key(KeyEvent::new(KeyKind::Down, Key::Escape));
    assert!(window.events.consumed());
    window.frame();

    assert!(!dragging.get());
    assert!(!targeted.get());
    assert_eq!(layer_children_count(&window), 1);

    // Releasing the mouse button after Escape must not trigger a drop or a second on_end.
    window.move_to(120.0, 30.0);
    window.up(120.0, 30.0);
    window.frame();

    assert_eq!(drops.get(), 0);
    assert_eq!(*outcomes.borrow(), [DragOutcome::Cancelled]);

    // 2. PointerCancel cancels a new drag cleanly too.
    window.move_to(20.0, 20.0);
    window.down(20.0, 20.0);
    window.move_to(110.0, 30.0);
    window.frame();

    assert!(dragging.get());
    assert!(targeted.get());

    window.events.pointer_cancel(
        Point::new(110.0, 30.0),
        PointerButton::Left,
        PointerSource::Mouse,
    );
    window.frame();

    assert!(!dragging.get());
    assert!(!targeted.get());
    assert_eq!(layer_children_count(&window), 1);
    assert_eq!(drops.get(), 0);
    assert_eq!(
        *outcomes.borrow(),
        [DragOutcome::Cancelled, DragOutcome::Cancelled]
    );
}

#[test]
fn unmounting_source_or_disabling_destination_while_dragging_cleans_up_state() {
    let show_source = State::new(true);
    let disable_dest = State::new(false);
    let dragging = State::new(false);
    let targeted = State::new(false);
    let outcomes = Rc::new(RefCell::new(Vec::<DragOutcome>::new()));

    let source = If::new(
        move || show_source.get(),
        Rectangle
            .fill(BLUE)
            .frame(60.0, 60.0)
            .draggable_with(1_u32, {
                let outcomes = outcomes.clone();

                move |o| {
                    o.dragging(dragging)
                        .preview(|| Rectangle.fill(RED).frame(20.0, 20.0))
                        .on_end(move |outcome| outcomes.borrow_mut().push(outcome))
                }
            }),
    );
    let dest = Rectangle
        .fill(GREEN)
        .frame(80.0, 80.0)
        .drop_destination_with(|_: u32, _| true, move |o| o.is_targeted(targeted))
        .disabled(move || disable_dest.get());

    let mut window = layered(
        HStack::new().spacing(20.0).child(source).child(dest),
        200.0,
        100.0,
    );

    // Start dragging over destination.
    window.move_to(20.0, 20.0);
    window.down(20.0, 20.0);
    window.move_to(110.0, 30.0);
    window.frame();

    assert!(dragging.get());
    assert!(targeted.get());

    // Disabling the destination untargets it immediately while drag continues.
    disable_dest.set(true);
    window.frame();

    assert!(dragging.get());
    assert!(!targeted.get());

    // Unmounting the source cancels the drag cleanly.
    show_source.set(false);
    window.frame();

    assert!(!dragging.get());
    assert_eq!(layer_children_count(&window), 1);
    assert_eq!(*outcomes.borrow(), [DragOutcome::Cancelled]);
}

#[test]
fn in_place_view_update_preserves_active_drag_and_uses_updated_callbacks() {
    let revision = State::new(1_u32);
    let dragging = State::new(false);
    let targeted = State::new(false);
    let target_events = Rc::new(RefCell::new(Vec::<bool>::new()));
    let dropped_info = Rc::new(RefCell::new(Vec::<String>::new()));

    let items = Prop::from_fn(move || vec![(1_u32, revision.get())]);
    let root = VStack::new()
        .spacing(0.0)
        .child(ForEach::new(items, |item| item.0, {
            let target_events = target_events.clone();
            let dropped_info = dropped_info.clone();

            move |(_, rev)| {
                let rev = *rev;
                let target_events = target_events.clone();
                let dropped_info_end = dropped_info.clone();
                let dropped_info_drop = dropped_info.clone();

                let src = Rectangle
                    .fill(BLUE)
                    .frame(60.0, 60.0)
                    .draggable_with(rev, move |o| {
                        let dropped_info_end = dropped_info_end.clone();

                        o.dragging(dragging).on_end(move |outcome| {
                            dropped_info_end
                                .borrow_mut()
                                .push(format!("end_rev{rev}:{outcome:?}"));
                        })
                    });
                let dst = Rectangle
                    .fill(GREEN)
                    .frame(80.0, 80.0)
                    .drop_destination_with(
                        move |payload: u32, _| {
                            dropped_info_drop
                                .borrow_mut()
                                .push(format!("drop_rev{rev}:payload{payload}"));

                            true
                        },
                        move |o| {
                            let target_events = target_events.clone();

                            o.is_targeted(targeted)
                                .on_targeted(move |on| target_events.borrow_mut().push(on))
                        },
                    );

                HStack::new().spacing(20.0).child(src).child(dst)
            }
        }));

    let mut window = layered(root, 200.0, 100.0);

    let src_path_before = window.path_at(20.0, 40.0);
    let dst_path_before = window.path_at(110.0, 30.0);

    // Start dragging while revision == 1, hover destination.
    window.move_to(20.0, 40.0);
    window.down(20.0, 40.0);
    window.move_to(110.0, 30.0);
    window.frame();

    assert!(dragging.get());
    assert!(targeted.get());
    assert_eq!(*target_events.borrow(), [true]);

    // Trigger an in-place ForEach row update while drag is active!
    revision.set(2);
    window.frame();
    window.relayout();

    // The exact same elements stayed mounted (updated in place).
    assert_eq!(window.path_at(20.0, 40.0), src_path_before);
    assert_eq!(window.path_at(110.0, 30.0), dst_path_before);

    // Drag and targeting remain intact without spurious cancel or retarget flicker.
    assert!(dragging.get());
    assert!(targeted.get());
    assert_eq!(*target_events.borrow(), [true]);

    // Release over destination: original payload (1) is delivered to UPDATED revision 2 callbacks!
    window.up(110.0, 30.0);
    window.frame();

    assert!(!dragging.get());
    assert!(!targeted.get());
    assert_eq!(*target_events.borrow(), [true, false]);
    assert_eq!(
        *dropped_info.borrow(),
        ["drop_rev2:payload1", "end_rev2:Dropped"]
    );
}

#[test]
fn draggable_from_computes_payload_lazily_when_drag_starts() {
    let counter = State::new(10_u32);
    let dropped = Rc::new(Cell::new(None));
    let source = square()
        .frame(50.0, 50.0)
        .draggable_from(move || counter.get());
    let dest = square().frame(50.0, 50.0).drop_destination({
        let dropped = dropped.clone();

        move |value: u32, _| {
            dropped.set(Some(value));

            true
        }
    });
    let mut window = layered(
        HStack::new().spacing(10.0).child(source).child(dest),
        160.0,
        80.0,
    );

    counter.set(42);
    window.frame();

    window.move_to(20.0, 20.0);
    window.down(20.0, 20.0);
    window.move_to(80.0, 20.0);
    window.up(80.0, 20.0);
    window.frame();

    assert_eq!(dropped.get(), Some(42));
}

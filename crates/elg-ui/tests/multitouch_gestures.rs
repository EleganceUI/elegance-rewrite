//! End-to-end tests of 2-finger touch pinch and rotation synthesis flowing from `elg-platform`
//! through `elg-ui`'s event dispatcher into `MagnifyGesture`, `RotateGesture`, `on_magnify`,
//! `on_rotate`, and single-finger touch handlers.

mod common;

use common::{Window, square};
use elg_platform::web::translate::TouchTranslator;
use elg_platform::{InputEvent, Modifiers, WindowId};
use elg_ui::{DragGesture, EventExt, MagnifyGesture, RotateGesture, ViewExt};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn dispatch(window: &mut Window, events: Vec<InputEvent>) {
    for event in &events {
        window.events.input(event);
    }
}

#[test]
fn two_finger_pinch_drives_magnify_gesture_and_cancels_single_finger_click() {
    let phases: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let last_scale = Rc::new(Cell::new(1.0_f32));
    let last_x = Rc::new(Cell::new(0.0_f32));
    let clicks = Rc::new(Cell::new(0_u32));

    let view = square()
        .on_click({
            let clicks = clicks.clone();

            move |_| clicks.set(clicks.get() + 1)
        })
        .recognize(
            MagnifyGesture::new()
                .on_began({
                    let phases = phases.clone();

                    move |_| phases.borrow_mut().push("began")
                })
                .on_changed({
                    let phases = phases.clone();
                    let last_scale = last_scale.clone();
                    let last_x = last_x.clone();

                    move |event| {
                        phases.borrow_mut().push("changed");
                        last_scale.set(event.scale);
                        last_x.set(event.location.x);
                    }
                })
                .on_ended({
                    let phases = phases.clone();

                    move |_| phases.borrow_mut().push("ended")
                }),
        );

    let mut window = Window::sized(view.frame(200.0, 200.0), 200.0, 200.0);
    let mut touch = TouchTranslator::new(WindowId(1));
    let none = Modifiers::default();

    // Two fingers land inside the 200x200 target at distance 40, midpoint (100, 100).
    dispatch(&mut window, touch.down(1, true, (80.0, 100.0), none, 0.0));
    dispatch(
        &mut window,
        touch.down(2, false, (120.0, 100.0), none, 0.01),
    );

    // Spread apart to distance 80 (2.0x), midpoint stays (100, 100).
    dispatch(&mut window, touch.move_to(1, (60.0, 100.0), none));
    dispatch(&mut window, touch.move_to(2, (140.0, 100.0), none));

    // Lift both fingers.
    dispatch(&mut window, touch.up(1, (60.0, 100.0), none));
    dispatch(&mut window, touch.up(2, (140.0, 100.0), none));

    assert_eq!(clicks.get(), 0, "pinch cancels any pending tap/click");
    assert_eq!(phases.borrow().first().copied(), Some("began"));
    assert_eq!(phases.borrow().last().copied(), Some("ended"));
    assert!(
        (last_scale.get() - 2.0).abs() < 1e-3,
        "expected cumulative scale 2.0, got {}",
        last_scale.get()
    );
    assert!(
        (last_x.get() - 100.0).abs() < 1e-3,
        "expected midpoint x 100.0, got {}",
        last_x.get()
    );
}

#[test]
fn two_finger_twist_drives_rotate_gesture_with_clockwise_degrees() {
    let phases: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let total_degrees = Rc::new(Cell::new(0.0_f32));

    let view = square().recognize(
        RotateGesture::new()
            .on_began({
                let phases = phases.clone();

                move |_| phases.borrow_mut().push("began")
            })
            .on_changed({
                let phases = phases.clone();
                let total_degrees = total_degrees.clone();

                move |event| {
                    phases.borrow_mut().push("changed");
                    total_degrees.set(event.degrees);
                }
            })
            .on_ended({
                let phases = phases.clone();

                move |_| phases.borrow_mut().push("ended")
            }),
    );

    let mut window = Window::sized(view.frame(200.0, 200.0), 200.0, 200.0);
    let mut touch = TouchTranslator::new(WindowId(1));
    let none = Modifiers::default();

    // Finger 1 fixed at (100, 100), finger 2 starts east at (160, 100).
    dispatch(&mut window, touch.down(1, true, (100.0, 100.0), none, 0.0));
    dispatch(
        &mut window,
        touch.down(2, false, (160.0, 100.0), none, 0.01),
    );

    // Rotate 90 degrees clockwise (south in y-down screen coordinates) to (100, 160).
    dispatch(&mut window, touch.move_to(2, (100.0, 160.0), none));
    // Rotate another 45 degrees clockwise to (100 - 60*sqrt(2)/2, 100 + 60*sqrt(2)/2).
    let diag = 60.0 * std::f32::consts::FRAC_1_SQRT_2;
    dispatch(
        &mut window,
        touch.move_to(2, (100.0 - diag, 100.0 + diag), none),
    );
    dispatch(&mut window, touch.up(2, (100.0 - diag, 100.0 + diag), none));

    assert_eq!(*phases.borrow(), ["began", "changed", "changed", "ended"]);
    assert!(
        (total_degrees.get() - 135.0).abs() < 1e-2,
        "expected 135 deg clockwise, got {}",
        total_degrees.get()
    );
}

#[test]
fn simultaneous_pinch_and_rotate_and_cancellation_deliver_clean_lifecycle() {
    let magnified = Rc::new(Cell::new(1.0_f32));
    let rotated = Rc::new(Cell::new(0.0_f32));
    let magnify_cancelled = Rc::new(Cell::new(0_u32));
    let rotate_cancelled = Rc::new(Cell::new(0_u32));

    let view = square()
        .recognize(
            MagnifyGesture::new()
                .on_changed({
                    let magnified = magnified.clone();

                    move |event| magnified.set(event.scale)
                })
                .on_cancelled({
                    let magnify_cancelled = magnify_cancelled.clone();

                    move || magnify_cancelled.set(magnify_cancelled.get() + 1)
                }),
        )
        .recognize(
            RotateGesture::new()
                .on_changed({
                    let rotated = rotated.clone();

                    move |event| rotated.set(event.degrees)
                })
                .on_cancelled({
                    let rotate_cancelled = rotate_cancelled.clone();

                    move || rotate_cancelled.set(rotate_cancelled.get() + 1)
                }),
        );

    let mut window = Window::sized(view.frame(200.0, 200.0), 200.0, 200.0);
    let mut touch = TouchTranslator::new(WindowId(1));
    let none = Modifiers::default();

    dispatch(&mut window, touch.down(1, true, (100.0, 100.0), none, 0.0));
    dispatch(
        &mut window,
        touch.down(2, false, (140.0, 100.0), none, 0.01),
    );

    // Double the distance (40 -> 80) AND rotate 90 deg clockwise to (100, 180).
    dispatch(&mut window, touch.move_to(2, (100.0, 180.0), none));

    assert!((magnified.get() - 2.0).abs() < 1e-3);
    assert!((rotated.get() - 90.0).abs() < 1e-2);

    // System touch cancel cancels both active gestures.
    dispatch(&mut window, touch.cancel(2, (0.0, 0.0)));

    assert_eq!(magnify_cancelled.get(), 1);
    assert_eq!(rotate_cancelled.get(), 1);
}

#[test]
fn single_finger_touch_drag_and_tap_remain_unaffected() {
    let dragged = Rc::new(Cell::new(0_u32));
    let clicked = Rc::new(Cell::new(0_u32));
    let magnified = Rc::new(Cell::new(0_u32));

    let view = square()
        .on_click({
            let clicked = clicked.clone();

            move |_| clicked.set(clicked.get() + 1)
        })
        .on_magnify({
            let magnified = magnified.clone();

            move |_| magnified.set(magnified.get() + 1)
        })
        .recognize(DragGesture::new().on_changed({
            let dragged = dragged.clone();

            move |_| dragged.set(dragged.get() + 1)
        }));

    let mut window = Window::sized(view.frame(200.0, 200.0), 200.0, 200.0);
    let mut touch = TouchTranslator::new(WindowId(1));
    let none = Modifiers::default();

    // Single-finger tap.
    dispatch(&mut window, touch.down(1, true, (50.0, 50.0), none, 0.0));
    dispatch(&mut window, touch.up(1, (50.0, 50.0), none));
    assert_eq!(clicked.get(), 1);
    assert_eq!(magnified.get(), 0);

    // Single-finger drag.
    dispatch(&mut window, touch.down(2, true, (50.0, 50.0), none, 1.0));
    dispatch(&mut window, touch.move_to(2, (90.0, 50.0), none));
    dispatch(&mut window, touch.up(2, (90.0, 50.0), none));
    assert!(dragged.get() > 0);
    assert_eq!(magnified.get(), 0);
}

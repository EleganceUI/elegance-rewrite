//! Hover binding (`.hovered`) and local hover position (`.on_hover_position`) ergonomics.

mod common;

use common::{Window, square};
use elg_core::set_time_override;
use elg_geometry::Point;
use elg_reactive::{State, flush_effects};
use elg_ui::{Button, EventExt, If, ViewExt};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[test]
fn hovered_binding_tracks_enter_leave_window_exit_and_removal() {
    let is_hovered = State::new(false);
    let shown = State::new(true);
    let mut window = Window::new(If::new(shown, square().hovered(is_hovered)));

    assert!(!is_hovered.get());

    // Outside the centered 50x50 view (at 25..75, 25..75).
    window.move_to(5.0, 5.0);
    assert!(!is_hovered.get());

    // Enter the view.
    window.move_to(40.0, 40.0);
    assert!(is_hovered.get());

    // Leave the view.
    window.move_to(5.0, 5.0);
    assert!(!is_hovered.get());

    // Re-enter and leave the window.
    window.move_to(40.0, 40.0);
    assert!(is_hovered.get());
    window.events.pointer_left();
    assert!(!is_hovered.get());

    // Re-enter, then remove the view while hovered: resets to false.
    window.move_to(40.0, 40.0);
    assert!(is_hovered.get());
    shown.set(false);
    flush_effects();
    window.relayout();
    window.events.revalidate();
    assert!(!is_hovered.get());
}

#[test]
fn hovered_binding_respects_environment_hover_delay() {
    set_time_override(Some(10.0));

    let is_hovered = State::new(false);
    let mut window = Window::new(
        square()
            .hovered(is_hovered)
            .hover_delay_with(|delay| delay.enter(0.5).exit(0.25)),
    );

    window.move_to(40.0, 40.0);
    assert!(!is_hovered.get(), "waiting for enter delay");

    set_time_override(Some(10.6));
    window.events.tick();
    assert!(is_hovered.get());

    window.move_to(5.0, 5.0);
    assert!(is_hovered.get(), "waiting for exit delay");

    set_time_override(Some(10.9));
    window.events.tick();
    assert!(!is_hovered.get());

    set_time_override(None);
}

#[test]
fn on_hover_position_reports_local_coordinates_and_none_on_exit() {
    let seen: Rc<RefCell<Vec<Option<Point>>>> = Rc::default();
    let seen_in = seen.clone();
    // Window::new places the 50x50 view at (25, 25).
    let mut window = Window::new(square().on_hover_position(move |pos| {
        seen_in.borrow_mut().push(pos);
    }));

    // Outside view: nothing reported.
    window.move_to(5.0, 5.0);
    assert!(seen.borrow().is_empty());

    // Enter at window (35, 45) -> local (10, 20).
    window.move_to(35.0, 45.0);
    assert_eq!(*seen.borrow(), [Some(Point::new(10.0, 20.0))]);

    // Moving to the same point deduplicates.
    window.move_to(35.0, 45.0);
    assert_eq!(*seen.borrow(), [Some(Point::new(10.0, 20.0))]);

    // Move to window (60, 50) -> local (35, 25).
    window.move_to(60.0, 50.0);
    assert_eq!(
        *seen.borrow(),
        [Some(Point::new(10.0, 20.0)), Some(Point::new(35.0, 25.0))]
    );

    // Exit view -> None once.
    window.move_to(5.0, 5.0);
    assert_eq!(
        *seen.borrow(),
        [
            Some(Point::new(10.0, 20.0)),
            Some(Point::new(35.0, 25.0)),
            None
        ]
    );

    // Moving further outside does not repeat None.
    window.move_to(2.0, 2.0);
    assert_eq!(seen.borrow().len(), 3);

    // Re-enter then leave window -> reports Some then None.
    window.move_to(30.0, 30.0);
    window.events.pointer_left();
    assert_eq!(
        *seen.borrow(),
        [
            Some(Point::new(10.0, 20.0)),
            Some(Point::new(35.0, 25.0)),
            None,
            Some(Point::new(5.0, 5.0)),
            None
        ]
    );
}

#[test]
fn on_hover_position_does_not_consume_clicks_or_drags() {
    let clicked = Rc::new(Cell::new(0_usize));
    let dragged = Rc::new(Cell::new(0_usize));
    let positions: Rc<RefCell<Vec<Option<Point>>>> = Rc::default();

    let clicked_in = clicked.clone();
    let positions_in = positions.clone();

    // Button wrapped in on_hover_position still receives clicks.
    let mut click_window = Window::fill(
        Button::new("Tap", move || clicked_in.set(clicked_in.get() + 1))
            .frame(80.0, 40.0)
            .on_hover_position(move |pos| positions_in.borrow_mut().push(pos)),
    );

    click_window.move_to(20.0, 15.0);
    click_window.click(20.0, 15.0);
    assert_eq!(clicked.get(), 1, "button click must not be consumed");
    assert_eq!(*positions.borrow(), [Some(Point::new(20.0, 15.0))]);

    // Drag gesture inside on_hover_position still receives drags.
    let dragged_in = dragged.clone();
    let drag_positions: Rc<RefCell<Vec<Option<Point>>>> = Rc::default();
    let drag_pos_in = drag_positions.clone();

    let mut drag_window = Window::fill(
        square()
            .frame(80.0, 80.0)
            .on_drag(move |_| dragged_in.set(dragged_in.get() + 1))
            .on_hover_position(move |pos| drag_pos_in.borrow_mut().push(pos)),
    );

    drag_window.move_to(10.0, 10.0);
    drag_window.down(10.0, 10.0);
    drag_window.move_to(40.0, 40.0);
    drag_window.up(40.0, 40.0);

    assert!(dragged.get() >= 1, "drag gesture must not be consumed");
    assert_eq!(
        drag_positions.borrow().first().copied(),
        Some(Some(Point::new(10.0, 10.0)))
    );
}

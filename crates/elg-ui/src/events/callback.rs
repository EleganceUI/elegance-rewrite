//! The closures that an app gives as actions. Any `FnMut` will do, so that an action can change
//! what it captured, as `move || count += 1` does. The views hold them as shared `Fn`s that run one
//! call at a time: a call that an action makes of itself, through an event it causes, is skipped,
//! since the action is running and has the state that the call would use.

use std::cell::RefCell;
use std::rc::Rc;

/// An action with no arguments.
pub(crate) fn action(f: impl FnMut() + 'static) -> Rc<dyn Fn()> {
    let f = RefCell::new(f);

    Rc::new(move || {
        if let Ok(mut f) = f.try_borrow_mut() {
            f();
        }
    })
}

/// An action that hears an event or a value that it borrows.
pub(crate) fn action_with<A: ?Sized + 'static>(f: impl FnMut(&A) + 'static) -> Rc<dyn Fn(&A)> {
    let f = RefCell::new(f);

    Rc::new(move |event: &A| {
        if let Ok(mut f) = f.try_borrow_mut() {
            f(event);
        }
    })
}

/// An action that hears a value it is given, such as a flag or a point.
pub(crate) fn action_of<A: 'static>(f: impl FnMut(A) + 'static) -> Rc<dyn Fn(A)> {
    let f = RefCell::new(f);

    Rc::new(move |value: A| {
        if let Ok(mut f) = f.try_borrow_mut() {
            f(value);
        }
    })
}

/// An action that hears two values, such as the previous and current values in `on_change`.
pub(crate) fn action_pair<A: 'static, B: 'static>(
    f: impl FnMut(A, B) + 'static,
) -> Rc<dyn Fn(A, B)> {
    let f = RefCell::new(f);

    Rc::new(move |first: A, second: B| {
        if let Ok(mut f) = f.try_borrow_mut() {
            f(first, second);
        }
    })
}

/// An action that says whether it consumed an event, which a skipped call did not.
pub(crate) fn filter<A: ?Sized + 'static>(
    f: impl FnMut(&A) -> bool + 'static,
) -> Rc<dyn Fn(&A) -> bool> {
    let f = RefCell::new(f);

    Rc::new(move |event: &A| match f.try_borrow_mut() {
        Ok(mut f) => f(event),
        Err(_) => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Where a test keeps the action that calls itself.
    type Slot<F> = Rc<RefCell<Option<F>>>;
    type Taker = Rc<dyn Fn(&i32) -> bool>;

    #[test]
    fn a_call_that_an_action_makes_of_itself_is_skipped_and_the_next_one_runs() {
        let slot: Slot<Rc<dyn Fn()>> = Rc::default();
        let runs = Rc::new(Cell::new(0));
        let (again, counted) = (slot.clone(), runs.clone());
        let run = action(move || {
            counted.set(counted.get() + 1);

            let inner = again.borrow().clone();

            if let Some(inner) = inner {
                inner();
            }
        });

        *slot.borrow_mut() = Some(run.clone());

        run();

        assert_eq!(runs.get(), 1, "the call inside it did not run it again");

        run();

        assert_eq!(runs.get(), 2);

        slot.borrow_mut().take();
    }

    #[test]
    fn an_event_filter_that_is_skipped_does_not_consume() {
        let slot: Slot<Taker> = Rc::default();
        let again = slot.clone();
        let seen = Rc::new(Cell::new(None));
        let noted = seen.clone();
        let run = filter(move |event: &i32| {
            let inner = again.borrow().clone();

            if let Some(inner) = inner {
                noted.set(Some(inner(event)));
            }

            true
        });

        *slot.borrow_mut() = Some(run.clone());

        assert!(run(&1));
        assert_eq!(seen.get(), Some(false));

        slot.borrow_mut().take();
    }
}

//! `on_appear`, `on_disappear`, `on_change`, `task`, `task_id`, and `id`: view lifecycle hooks,
//! reactive observers, scoped background/async tasks, and explicit view identity.

mod common;

use common::Window;
use elg_animation::{Animation, Transition, set_frame_time, with_animation};
use elg_core::ui_tasks::run_ui_tasks;
use elg_paint::Color;
use elg_reactive::{State, computed, every, flush_effects, run_due_timers, run_lifecycle_actions};
use elg_ui::{
    Component, If, ImplicitAnimationExt, IntoView, LifecycleExt, Rectangle, ShapeExt, TaskHandle,
    TaskToken, Text, TransitionExt, Watch,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

type Log = Rc<RefCell<Vec<&'static str>>>;

/// The UI task queue is process-wide, so tests that drain it take turns.
static UI_TASK_LOCK: Mutex<()> = Mutex::new(());

fn noted(log: &Log, what: &'static str) -> impl FnMut() + 'static {
    let log = log.clone();

    move || log.borrow_mut().push(what)
}

fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let start = Instant::now();

    while start.elapsed() < timeout {
        run_ui_tasks();
        flush_effects();

        if condition() {
            return true;
        }

        std::thread::sleep(Duration::from_millis(5));
    }

    run_ui_tasks();
    flush_effects();

    condition()
}

#[test]
fn a_view_appears_after_the_update_that_added_it_and_once() {
    let log = Log::default();
    let _window = Window::fill(
        Rectangle
            .fill(Color::BLACK)
            .on_appear(noted(&log, "appear")),
    );

    // Not while the view is being built.
    assert!(log.borrow().is_empty());
    assert!(run_lifecycle_actions());
    assert_eq!(*log.borrow(), ["appear"]);
    assert!(!run_lifecycle_actions());
}

#[test]
fn a_view_that_is_gone_disappears_after_the_update_and_only_if_it_appeared() {
    let log = Log::default();
    let shown = State::new(true);
    let _window = Window::fill(If::new(
        shown,
        Rectangle
            .fill(Color::BLACK)
            .on_appear(noted(&log, "appear"))
            .on_disappear(noted(&log, "gone")),
    ));

    run_lifecycle_actions();
    shown.set(false);
    flush_effects();

    // Queued, and not run while the branch is taken down.
    assert_eq!(*log.borrow(), ["appear"]);

    run_lifecycle_actions();

    assert_eq!(*log.borrow(), ["appear", "gone"]);

    // Shown and removed again before it got to appear: neither runs.
    log.borrow_mut().clear();
    shown.set(true);
    flush_effects();
    shown.set(false);
    flush_effects();
    run_lifecycle_actions();

    assert!(log.borrow().is_empty());
}

#[test]
fn a_timer_started_in_on_appear_stops_with_the_view() {
    let ticks = Rc::new(Cell::new(0));
    let counted = ticks.clone();
    let shown = State::new(true);
    let _window = Window::fill(If::new(
        shown,
        Rectangle.fill(Color::BLACK).on_appear(move || {
            let counted = counted.clone();

            // Kept by the scope of the view, which ends it.
            std::mem::forget(every(0.5, move || counted.set(counted.get() + 1)));
        }),
    ));

    run_lifecycle_actions();
    run_due_timers(elg_core::seconds_now() + 0.6);

    assert_eq!(ticks.get(), 1);

    shown.set(false);
    flush_effects();
    run_due_timers(elg_core::seconds_now() + 5.0);

    assert_eq!(ticks.get(), 1, "the timer ended with the view");
}

#[test]
fn on_change_reports_old_and_new_values_and_cleans_up_with_view_scope() {
    let count = State::new(1_i32);
    let unrelated = State::new(0_i32);
    let shown = State::new(true);
    let seen: Rc<RefCell<Vec<(i32, i32)>>> = Rc::default();
    let seen_in = seen.clone();

    let _window = Window::fill(If::new(
        shown,
        Rectangle
            .fill(Color::BLACK)
            .on_change(count, move |old, new| {
                // Reading unrelated state inside the callback must not subscribe the observer.
                let _ = unrelated.get();
                seen_in.borrow_mut().push((old, new));
            }),
    ));

    assert!(seen.borrow().is_empty(), "default on_change skips initial");

    // Equal writes do not fire.
    count.set(1);
    flush_effects();
    assert!(seen.borrow().is_empty());

    count.set(2);
    flush_effects();
    assert_eq!(*seen.borrow(), [(1, 2)]);

    // Changing state read inside the callback must not re-fire on_change.
    unrelated.set(99);
    flush_effects();
    assert_eq!(*seen.borrow(), [(1, 2)]);

    count.set(5);
    flush_effects();
    assert_eq!(*seen.borrow(), [(1, 2), (2, 5)]);

    // Unmounting cleans up the observer.
    shown.set(false);
    flush_effects();
    count.set(10);
    flush_effects();
    assert_eq!(*seen.borrow(), [(1, 2), (2, 5)]);
}

#[test]
fn on_change_with_initial_fires_on_mount_and_works_with_computed_and_watch() {
    let base = State::new(3_i32);
    let doubled = computed(move || base.get() * 2);
    let seen_computed: Rc<RefCell<Vec<(i32, i32)>>> = Rc::default();
    let seen_watch: Rc<RefCell<Vec<(bool, bool)>>> = Rc::default();
    let c_log = seen_computed.clone();
    let w_log = seen_watch.clone();

    let _window = Window::fill(
        Rectangle
            .fill(Color::BLACK)
            .on_change_with(
                doubled,
                move |old, new| c_log.borrow_mut().push((old, new)),
                |options| options.initial(true),
            )
            .on_change_with(
                Watch(move || base.get() > 4),
                move |old, new| w_log.borrow_mut().push((old, new)),
                |options| options.initial(true),
            ),
    );

    assert_eq!(*seen_computed.borrow(), [(6, 6)]);
    assert_eq!(*seen_watch.borrow(), [(false, false)]);

    base.set(5);
    flush_effects();

    assert_eq!(*seen_computed.borrow(), [(6, 6), (6, 10)]);
    assert_eq!(*seen_watch.borrow(), [(false, false), (false, true)]);
}

#[test]
fn task_starts_on_appear_runs_background_work_and_cancels_on_disappear() {
    let _guard = UI_TASK_LOCK.lock().unwrap();
    let shown = State::new(true);
    let result = State::new(0_i32);
    let started = Rc::new(Cell::new(0_usize));
    let cancelled_hook = Rc::new(Cell::new(false));
    let captured_token: Rc<RefCell<Option<TaskToken>>> = Rc::default();
    let ticks = Rc::new(Cell::new(0_usize));

    let started_in = started.clone();
    let cancelled_in = cancelled_hook.clone();
    let token_in = captured_token.clone();
    let ticks_in = ticks.clone();

    let _window = Window::fill(If::new(
        shown,
        Rectangle.fill(Color::BLACK).task(move |task| {
            started_in.set(started_in.get() + 1);
            *token_in.borrow_mut() = Some(task.token());

            let cancelled = cancelled_in.clone();
            task.on_cancel(move || cancelled.set(true));

            let counted = ticks_in.clone();
            std::mem::forget(every(0.5, move || counted.set(counted.get() + 1)));

            task.spawn(
                move |token| {
                    assert!(!token.is_cancelled());
                    42_i32
                },
                move |value| result.set(value),
            );
        }),
    ));

    // Not started before appear.
    assert_eq!(started.get(), 0);

    run_lifecycle_actions();
    assert_eq!(started.get(), 1);
    assert!(wait_until(Duration::from_secs(2), || result.get() == 42));

    run_due_timers(elg_core::seconds_now() + 0.6);
    assert_eq!(ticks.get(), 1);

    // Disappear cancels token, runs on_cancel hook, and ends scoped timers.
    shown.set(false);
    flush_effects();

    assert!(cancelled_hook.get());
    assert!(
        captured_token
            .borrow()
            .as_ref()
            .is_some_and(TaskToken::is_cancelled)
    );

    run_due_timers(elg_core::seconds_now() + 5.0);
    assert_eq!(ticks.get(), 1, "scoped timer stopped on task cancel");
}

#[test]
fn task_removed_before_appear_never_starts_and_cancelled_spawn_skips_completion() {
    let _guard = UI_TASK_LOCK.lock().unwrap();
    let shown = State::new(true);
    let started = Rc::new(Cell::new(0_usize));
    let started_in = started.clone();

    let _window = Window::fill(If::new(
        shown,
        Rectangle.fill(Color::BLACK).task(move |_| {
            started_in.set(started_in.get() + 1);
        }),
    ));

    shown.set(false);
    flush_effects();
    run_lifecycle_actions();
    assert_eq!(started.get(), 0);

    // Now test a spawned background job cancelled before it completes.
    let active = State::new(true);
    let completion_ran = Rc::new(Cell::new(false));
    let completion_in = completion_ran.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let entered_tx = Arc::new(Mutex::new(Some(entered_tx)));

    let _window2 = Window::fill(If::new(
        active,
        Rectangle.fill(Color::BLACK).task(move |task| {
            let completion = completion_in.clone();
            let entered_tx = entered_tx.clone();
            let release_rx = release_rx.clone();

            task.spawn(
                move |token| {
                    if let Some(tx) = entered_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    let _ = release_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(2));
                    token.is_cancelled()
                },
                move |_| completion.set(true),
            );
        }),
    ));

    run_lifecycle_actions();
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("worker started");

    // Cancel by unmounting before the worker finishes.
    active.set(false);
    flush_effects();
    let _ = release_tx.send(());
    std::thread::sleep(Duration::from_millis(30));
    run_ui_tasks();

    assert!(
        !completion_ran.get(),
        "cancelled task must not run UI completion"
    );
}

#[test]
fn task_spawn_future_and_manual_handle_cancel() {
    let _guard = UI_TASK_LOCK.lock().unwrap();
    let resolved = State::new(String::new());
    let dropped_flag = Rc::new(Cell::new(false));
    let handle_slot: Rc<RefCell<Option<TaskHandle>>> = Rc::default();

    struct DropGuard(Rc<Cell<bool>>);
    impl Drop for DropGuard {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    let dropped_in = dropped_flag.clone();
    let handle_in = handle_slot.clone();

    let _window = Window::fill(Rectangle.fill(Color::BLACK).task(move |task| {
        *handle_in.borrow_mut() = Some(task.handle());

        let task_bg = task.clone();
        task.spawn_future(async move {
            let text = task_bg.background(|_| "ready".to_owned()).await;
            resolved.set(text);
        });

        let guard = DropGuard(dropped_in.clone());
        task.spawn_future(async move {
            let _keep = guard;
            std::future::pending::<()>().await;
        });
    }));

    run_lifecycle_actions();
    assert!(wait_until(Duration::from_secs(2), || {
        resolved.get() == "ready"
    }));
    assert!(
        !dropped_flag.get(),
        "pending future stays alive until cancel"
    );

    let handle = handle_slot.borrow().clone().unwrap();
    handle.cancel();

    assert!(handle.is_cancelled());
    assert!(
        dropped_flag.get(),
        "cancelling handle drops pending local futures immediately"
    );
}

#[test]
fn task_id_cancels_and_restarts_when_key_changes() {
    let _guard = UI_TASK_LOCK.lock().unwrap();
    let key = State::new(1_u32);
    let shown = State::new(true);
    let events: Rc<RefCell<Vec<String>>> = Rc::default();
    let worker_runs = Arc::new(AtomicUsize::new(0));
    let last_result = State::new(0_u32);

    let events_in = events.clone();
    let worker_in = worker_runs.clone();

    let _window = Window::fill(If::new(
        shown,
        Rectangle.fill(Color::BLACK).task_id(key, move |task| {
            let current = key.get();
            events_in.borrow_mut().push(format!("start:{current}"));

            let events_cancel = events_in.clone();
            task.on_cancel(move || events_cancel.borrow_mut().push(format!("cancel:{current}")));

            let worker = worker_in.clone();
            task.spawn(
                move |_| {
                    worker.fetch_add(1, Ordering::Relaxed);
                    current * 10
                },
                move |value| last_result.set(value),
            );
        }),
    ));

    // Key change before appear does not start early; appear runs once for the latest key.
    key.set(2);
    flush_effects();
    assert!(events.borrow().is_empty());

    run_lifecycle_actions();
    assert_eq!(*events.borrow(), ["start:2"]);
    assert!(wait_until(Duration::from_secs(2), || {
        last_result.get() == 20
    }));

    // Equal write does not restart.
    key.set(2);
    flush_effects();
    assert_eq!(*events.borrow(), ["start:2"]);

    // Changing key cancels previous task and starts new one.
    key.set(3);
    flush_effects();
    assert_eq!(*events.borrow(), ["start:2", "cancel:2", "start:3"]);
    assert!(wait_until(Duration::from_secs(2), || {
        last_result.get() == 30
    }));
    assert_eq!(worker_runs.load(Ordering::Relaxed), 2);

    // Disappearing cancels the active keyed task.
    shown.set(false);
    flush_effects();
    assert_eq!(
        *events.borrow(),
        ["start:2", "cancel:2", "start:3", "cancel:3"]
    );
}

#[derive(Clone)]
struct StatefulCounter {
    probe: Rc<RefCell<Option<State<i32>>>>,
    appear_count: Rc<Cell<usize>>,
    disappear_count: Rc<Cell<usize>>,
}

impl Component for StatefulCounter {
    fn body(&self) -> impl IntoView {
        let count = State::new(0_i32);
        *self.probe.borrow_mut() = Some(count);

        let appear = self.appear_count.clone();
        let disappear = self.disappear_count.clone();

        Text::new(count.map(|value| value.to_string()))
            .on_appear(move || appear.set(appear.get() + 1))
            .on_disappear(move || disappear.set(disappear.get() + 1))
    }
}

#[test]
fn id_resets_state_and_scope_when_key_changes() {
    let key = State::new("first".to_owned());
    let probe: Rc<RefCell<Option<State<i32>>>> = Rc::default();
    let appear_count = Rc::new(Cell::new(0_usize));
    let disappear_count = Rc::new(Cell::new(0_usize));

    let component = StatefulCounter {
        probe: probe.clone(),
        appear_count: appear_count.clone(),
        disappear_count: disappear_count.clone(),
    };

    let _window = Window::fill(component.id(key));
    run_lifecycle_actions();

    assert_eq!(appear_count.get(), 1);
    assert_eq!(disappear_count.get(), 0);

    let first_state = probe.borrow().unwrap();
    first_state.set(99);
    assert_eq!(first_state.get(), 99);

    // Setting the same key preserves state.
    key.set("first".to_owned());
    flush_effects();
    assert_eq!(probe.borrow().unwrap().get(), 99);
    assert_eq!(appear_count.get(), 1);

    // Changing the key tears down the old scope and mounts fresh state.
    key.set("second".to_owned());
    flush_effects();
    run_lifecycle_actions();

    assert_eq!(disappear_count.get(), 1);
    assert_eq!(appear_count.get(), 2);

    let second_state = probe.borrow().unwrap();
    assert_eq!(
        second_state.get(),
        0,
        "fresh mount starts with initial state"
    );
    assert!(
        !first_state.is_alive(),
        "old state scope ended on key change"
    );
}

#[test]
fn id_participates_in_transitions_during_animated_key_changes() {
    set_frame_time(0.0);

    let key = State::new(1_i32);
    let mut window = Window::fill(
        Rectangle
            .fill(Color::BLACK)
            .transition(Transition::opacity())
            .id(key),
    );
    window.frame();

    let id_holder = window.root;
    assert_eq!(window.tree.children(id_holder).len(), 1);

    // Animated key change keeps the outgoing child animating out alongside the fresh child.
    with_animation(Animation::linear(1.0), || {
        key.set(2);
    });
    window.frame();

    assert_eq!(
        window.tree.children(id_holder).len(),
        2,
        "exiting instance stays attached during out-transition"
    );

    // Midway through the animation, both are still present and painting animates.
    set_frame_time(0.5);
    let mid = window.tree.paint(window.root, 1.0);
    assert!(mid.animating);
    assert_eq!(window.tree.children(id_holder).len(), 2);

    // After the animation finishes, paint schedules sync and relayout removes the exiting child.
    set_frame_time(1.5);
    let _ = window.tree.paint(window.root, 1.0);
    window.relayout();
    assert_eq!(
        window.tree.children(id_holder).len(),
        1,
        "exiting instance removed once transition completes"
    );

    // Also verify implicit `.animation(anim, key)` triggers transitions on `.id(key)`.
    set_frame_time(2.0);
    let implicit_key = State::new(1_i32);
    let mut implicit_window = Window::fill(
        Rectangle
            .fill(Color::BLACK)
            .transition(Transition::scale(0.5, elg_geometry::Alignment::CENTER))
            .id(implicit_key)
            .animation(Animation::linear(1.0), implicit_key),
    );
    implicit_window.frame();

    implicit_key.set(2);
    implicit_window.frame();
    assert_eq!(
        implicit_window.tree.children(implicit_window.root).len(),
        2,
        "implicit animation animates keyed id swap"
    );

    set_frame_time(0.0);
}

#[test]
fn task_token_cancellation_is_visible_across_threads() {
    let token = TaskToken::default();
    let seen = Arc::new(AtomicBool::new(false));
    let worker_token = token.clone();
    let seen_in = seen.clone();

    token.cancel();

    std::thread::spawn(move || {
        seen_in.store(worker_token.is_cancelled(), Ordering::Release);
    })
    .join()
    .unwrap();

    assert!(seen.load(Ordering::Acquire));
}

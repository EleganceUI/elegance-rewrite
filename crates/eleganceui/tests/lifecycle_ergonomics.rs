//! `elg!` DSL integration tests for lifecycle, task, identity, hover, and redaction modifiers.

use eleganceui::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn elg_dsl_supports_lifecycle_hover_identity_and_redacted_modifiers() {
    let count = State::new(0_i32);
    let step = State::new(0_i32);
    let is_hovered = State::new(false);
    let loading = State::new(true);
    let log: Rc<RefCell<Vec<(i32, i32)>>> = Rc::default();
    let log_in = log.clone();

    let view = elg! {
        VStack(spacing: 8) {
            Text("Title")
                .id("{step}")
                .on_change(count, move |old, new| log_in.borrow_mut().push((old, new)), initial: true)
                .task(|_task| {})
                .task_id(count, |_task| {})
            Text("Hover me")
                .hovered(is_hovered)
                .on_hover_position(|_pos| {})
            Text("Visible")
                .unredacted()
        }
        .redacted(loading)
        .redaction_style(.tertiary)
    };

    let tree = TreeRef::new();
    let _mount = Mount::new(&tree, &view, EnvironmentValues::new());

    assert_eq!(*log.borrow(), [(0, 0)]);

    count.set(1);
    flush_effects();

    assert_eq!(*log.borrow(), [(0, 0), (0, 1)]);

    // Changing step remounts the keyed Text without disturbing outer observers.
    step.set(1);
    flush_effects();

    assert_eq!(*log.borrow(), [(0, 0), (0, 1)]);
}

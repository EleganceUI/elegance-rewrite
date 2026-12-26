//! DSL usage of `draggable`, `draggable_from`, and `drop_destination` through `eleganceui::prelude::*`.

use eleganceui::prelude::*;
use elg_geometry::{Point, ProposedSize};
use elg_platform::{Modifiers, PointerButton};
use elg_ui::{EnvironmentValues, EventDispatcher, FocusKey, FocusManager, Mount, TreeRef};
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn dsl_draggable_and_drop_destination_modifiers_compile_and_deliver_payloads() {
    let dragging = State::new(false);
    let targeted = State::new(false);
    let received = Rc::new(RefCell::new(Vec::<(String, Point)>::new()));
    let received_drop = received.clone();

    let view = elg! {
        HStack(spacing: 20) {
            Rectangle()
                .fill(.accent)
                .frame(60, 60)
                .draggable(
                    "task-1".to_owned(),
                    preview: || Rectangle().fill(.danger).frame(30, 20),
                    dragging: dragging,
                    activation: .automatic,
                )
            Rectangle()
                .fill(.surface)
                .frame(80, 80)
                .drop_destination(
                    move |payload: String, at| {
                        received_drop.borrow_mut().push((payload, at));

                        true
                    },
                    is_targeted: targeted,
                    validate: |payload, _| !payload.is_empty(),
                )
        }
    };

    let tree = TreeRef::new();
    let focus = FocusManager::new(&tree);
    let mut env = EnvironmentValues::new();

    env.set::<FocusKey>(Some(focus.clone()));

    let wrapped = window_layer(view);
    let mount = Mount::new(&tree, &wrapped, env);
    let proposal = ProposedSize {
        width: Some(200.0),
        height: Some(100.0),
    };

    tree.place_settled(mount.root(), Point::default(), proposal);

    let mut events = EventDispatcher::new(&tree, mount.root(), focus);

    events.pointer_moved(Point::new(20.0, 20.0));
    events.pointer_button(
        PointerKind::Down,
        Point::new(20.0, 20.0),
        PointerButton::Left,
        1,
        Modifiers::default(),
    );
    events.pointer_moved(Point::new(110.0, 35.0));
    flush_effects();

    assert!(dragging.get());
    assert!(targeted.get());

    events.pointer_button(
        PointerKind::Up,
        Point::new(110.0, 35.0),
        PointerButton::Left,
        1,
        Modifiers::default(),
    );
    flush_effects();

    assert!(!dragging.get());
    assert!(!targeted.get());
    assert_eq!(
        *received.borrow(),
        [("task-1".to_owned(), Point::new(30.0, 35.0))]
    );
}

#[test]
fn dsl_supports_activation_dot_shorthands_and_turbofish_drop_destination() {
    let counter = State::new(5_u32);
    let view = elg! {
        VStack(spacing: 8) {
            Rectangle()
                .frame(40, 40)
                .draggable(1_u32, activation: .immediate)
            Rectangle()
                .frame(40, 40)
                .draggable_from(move || counter.get(), activation: .long_press)
            Rectangle()
                .frame(40, 40)
                .drop_destination::<u32>(|_, _| true)
        }
    };

    let tree = TreeRef::new();
    let mount = Mount::new(&tree, &view.into_view(), EnvironmentValues::new());
    let proposal = ProposedSize {
        width: Some(100.0),
        height: Some(200.0),
    };

    tree.place_settled(mount.root(), Point::default(), proposal);

    assert!(tree.frame(mount.root()).is_some());
}

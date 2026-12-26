//! What an app does with the events of all its windows: after the views in them, or before, and in the windows of
//! menus and popovers as well.

mod common;

use common::*;
use elg_app::{
    App, AppEvents, AppHandle, Built, FrameRequest, InputEvent, Key, ViewContent, WindowContent,
    WindowDesc, WindowHandle,
};
use elg_paint::Color;
use elg_platform::{Event, WindowId};
use elg_reactive::State;
use elg_ui::{
    EventExt, FloatingBoundary, FloatingContainerExt, FloatingExt, FloatingOptions, IntoView,
    KeyBinding, KeyKind, KeySequence, KeyTaken, Keymap, Menu, MenuBarItem, MenuBarPlacement,
    MenuBarView, MenuButton, MenuItem, MenuRole, PointerKind, Rectangle, ShapeExt, TextField,
    VStack, View, ViewExt,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const WINDOW: WindowId = WindowId(1);
const POPUP: WindowId = WindowId(2);
const MIDDLE: (f32, f32) = (200.0, 150.0);

/// What was heard, in order.
type Heard = Rc<RefCell<Vec<&'static str>>>;

/// A view's content that lets the test act as the turns of the loop go by.
struct Scripted {
    inner: ViewContent,
    turns: usize,
    act: Box<dyn FnMut(usize)>,
}

impl WindowContent for Scripted {
    fn build(&mut self, request: &FrameRequest) -> Built {
        self.inner.build(request)
    }

    fn input(&mut self, window: &WindowHandle, event: &InputEvent) -> bool {
        self.inner.input(window, event)
    }

    fn update(&mut self, window: &WindowHandle) -> bool {
        self.turns += 1;
        (self.act)(self.turns);

        self.inner.update(window)
    }

    fn changed(&mut self) -> bool {
        self.inner.changed()
    }

    fn attach_events(&mut self, events: &AppEvents) {
        self.inner.attach_events(events);
    }

    fn attach_menu_bar(&mut self, bar: &elg_ui::MenuBar, app: &AppHandle, drawn: bool) {
        self.inner.attach_menu_bar(bar, app, drawn);
    }

    fn key_taken(&self) -> KeyTaken {
        self.inner.key_taken()
    }
}

fn key(key: Key) -> Event {
    Event::Input {
        window: WINDOW,
        event: InputEvent::Key {
            pressed: true,
            key,
            modifiers: elg_app::Modifiers::default(),
            repeat: false,
        },
    }
}

fn typed(text: &str) -> Event {
    Event::Input {
        window: WINDOW,
        event: InputEvent::TextCommit(text.into()),
    }
}

fn click(control: &Control, window: WindowId, position: (f32, f32)) {
    for pressed in [true, false] {
        control.send(Event::Input {
            window,
            event: InputEvent::PointerButton {
                pressed,
                position,
                button: elg_app::PointerButton::Left,
                clicks: 1,
                modifiers: elg_app::Modifiers::default(),
                source: elg_app::PointerSource::Mouse,
            },
        });
    }
}

/// Runs an app that `set` was given, with a window of 400 by 300 that shows `view`. `act` does what the user does, by
/// the turn of the loop. The run ends at the 26th. Gives how many windows of popups had been made and destroyed by then.
fn run(set: impl Fn(&App), view: View, act: impl Fn(usize, &Control) + 'static) -> (usize, usize) {
    run_where(true, set, view, act)
}

/// The same where popups are windows of their own only if `popups`, and otherwise in the window.
fn run_where(
    popups: bool,
    set: impl Fn(&App),
    view: View,
    act: impl Fn(usize, &Control) + 'static,
) -> (usize, usize) {
    let mut h = Harness::new();

    h.control.popups_supported.set(popups);
    h.app.set_fonts(test_fonts());
    // Only the menus that a test gives, on macOS too.
    h.app.standard_menus(false);
    set(&h.app);

    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let windows = Rc::new(Cell::new((0, 0)));
    let noted = windows.clone();

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Events").size(400, 300),
        Scripted {
            inner: ViewContent::new(view),
            turns: 0,
            act: Box::new(move |turn| {
                if turn == 26 {
                    noted.set((
                        log.popup_windows.borrow().len(),
                        log.destroyed.borrow().len(),
                    ));
                    handle.quit();
                } else {
                    act(turn, &log);
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    windows.get()
}

/// Notes `name` as `wanted` goes down, and takes it if `takes`.
fn on(
    heard: &Heard,
    wanted: Key,
    name: &'static str,
    takes: bool,
) -> impl FnMut(&elg_ui::KeyEvent) -> bool + 'static {
    let heard = heard.clone();

    move |event| {
        let mine = event.kind == KeyKind::Down && event.key == wanted;

        if mine {
            heard.borrow_mut().push(name);
        }

        mine && takes
    }
}

#[test]
fn a_key_that_no_view_takes_comes_to_the_app_with_nothing_focused_and_one_that_is_taken_does_not() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let heard = Heard::default();
    let view = Rectangle
        .fill(Color::hex(0xDDDDDD))
        .focusable(true)
        .on_key(on(&heard, Key::Letter('A'), "view A", true))
        .on_key(on(&heard, Key::Letter('B'), "view B", false));

    run(
        |app| {
            app.on_key(on(&heard, Key::Letter('A'), "app A", true))
                .on_key(on(&heard, Key::Letter('B'), "app B", true));
        },
        view,
        |turn, control| match turn {
            6 => control.send(key(Key::Letter('B'))),
            8 => click(control, WINDOW, MIDDLE),
            10 => control.send(key(Key::Letter('A'))),
            12 => control.send(key(Key::Letter('B'))),
            _ => {}
        },
    );

    assert_eq!(*heard.borrow(), ["app B", "view A", "view B", "app B"]);
}

#[test]
fn what_the_app_hears_before_the_views_and_takes_reaches_none_of_them_and_types_nothing() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let heard = Heard::default();
    let text = State::new(String::new());

    run(
        |app| {
            app.on_key_capture(on(&heard, Key::Letter('A'), "app", true));
        },
        TextField::new("Name", text).frame(200.0, 24.0),
        |turn, control| match turn {
            6 => click(control, WINDOW, MIDDLE),
            10 => {
                control.send(key(Key::Letter('A')));
                control.send(typed("a"));
                control.send(key(Key::Letter('B')));
                control.send(typed("b"));
                // Text that comes by itself, as from an input method, is no key's.
                control.send(typed("c"));
            }
            _ => {}
        },
    );

    assert_eq!(*heard.borrow(), ["app"]);
    assert_eq!(text.get(), "bc");
}

#[test]
fn a_shortcut_of_the_app_works_while_a_popover_is_open_and_the_field_in_that_has_its_keys() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let heard = Heard::default();
    let text = State::new(String::new());
    let shown = State::new(false);
    let view = Rectangle
        .fill(Color::hex(0xFF3B30))
        .frame(50.0, 20.0)
        .floating(
            shown.binding(),
            move || TextField::new("Name", text).frame(100.0, 24.0),
            FloatingOptions::default(),
        );

    let (made, _) = run(
        |app| {
            app.on_key(on(&heard, Key::Function(5), "app F5", true))
                .on_key(on(&heard, Key::Backspace, "app Backspace", true));
        },
        view,
        move |turn, control| match turn {
            2 => shown.set(true),
            8 => click(control, POPUP, (64.0, 26.0)),
            14 => {
                control.send(typed("hi"));
                control.send(key(Key::Backspace));
                control.send(key(Key::Function(5)));
            }
            _ => {}
        },
    );

    assert_eq!(made, 1, "the popover is a window of its own");
    assert_eq!(text.get(), "h", "the field has Backspace");
    assert_eq!(*heard.borrow(), ["app F5"]);
}

/// Shows a popover, or a menu in place of it, for a view in the middle of the window, and presses F5 with something in it
/// focused. Every view hears of that, and so does the app, before the views and after them. Gives what they heard.
fn from_what_floats(popups: bool, menu: bool, opener_takes: bool) -> Vec<&'static str> {
    let heard = Heard::default();
    let key_of = |name, takes| on(&heard, Key::Function(5), name, takes);
    let shown = State::new(false);
    let noted = heard.clone();
    let content = move || {
        Rectangle
            .fill(Color::hex(0x34C759))
            .frame(100.0, 24.0)
            .focusable(true)
            .on_key(on(&noted, Key::Function(5), "in it", false))
    };
    let opener = Rectangle.fill(Color::hex(0xFF3B30)).frame(50.0, 20.0);
    let opener = if menu {
        MenuButton::new("File", move || content().into_view()).into_view()
    } else {
        // What the popover is for is beside it, and not around it.
        opener
            .on_key(key_of("beside", false))
            .floating(shown.binding(), content, FloatingOptions::default())
            .into_view()
    };
    let view = opener.on_key(key_of("around the opener", opener_takes));

    run_where(
        popups,
        |app| {
            app.on_key(on(&heard, Key::Function(5), "app", false))
                .on_key_capture(on(&heard, Key::Function(5), "app first", false));
        },
        view,
        move |turn, control| match turn {
            2 if !menu => shown.set(true),
            4 if menu => click(control, WINDOW, MIDDLE),
            // Focus goes into what floats.
            12 => control.send(key(if menu { Key::Down } else { Key::Tab })),
            16 => control.send(key(Key::Function(5))),
            _ => {}
        },
    );

    heard.take()
}

#[test]
fn a_key_that_a_popover_does_not_use_goes_on_around_the_view_that_opened_it_and_then_to_the_app() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();

    for popups in [true, false] {
        assert_eq!(
            from_what_floats(popups, false, false),
            ["app first", "in it", "around the opener", "app"],
            "popovers are windows: {popups}"
        );
        assert_eq!(
            from_what_floats(popups, false, true),
            ["app first", "in it", "around the opener"],
            "popovers are windows: {popups}"
        );
        // What is behind a menu is not what is typed for while it is open.
        assert_eq!(
            from_what_floats(popups, true, true),
            ["app first", "in it", "app"],
            "menus are windows: {popups}"
        );
    }
}

#[test]
fn escape_closes_a_popover_before_the_views_around_its_opener_hear_of_it() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();

    // In a window of its own, in the window, and in a part of that which shows what floats in it.
    for (popups, container) in [(true, false), (false, false), (false, true)] {
        let heard = Heard::default();
        let shown = State::new(false);
        let boundary = if container {
            FloatingBoundary::Container
        } else {
            FloatingBoundary::default()
        };
        let view = Rectangle
            .fill(Color::hex(0xFF3B30))
            .frame(50.0, 20.0)
            .floating(
                shown.binding(),
                || {
                    Rectangle
                        .fill(Color::hex(0x34C759))
                        .frame(100.0, 24.0)
                        .focusable(true)
                },
                FloatingOptions {
                    boundary,
                    ..FloatingOptions::default()
                },
            )
            .on_key(on(&heard, Key::Escape, "around the opener", true))
            .frame(300.0, 200.0);
        let view = if container {
            view.floating_container()
        } else {
            view
        };

        run_where(
            popups,
            |_| {},
            view,
            move |turn, control| match turn {
                2 => shown.set(true),
                12 => control.send(key(Key::Tab)),
                16 => control.send(key(Key::Escape)),
                _ => {}
            },
        );

        let how = format!("popovers are windows: {popups}, in a container: {container}");

        assert!(!shown.get(), "{how}");
        assert_eq!(*heard.borrow(), [""; 0], "{how}");
    }
}

/// Opens a menu of one item and presses Down, which the menu uses, F5, which it does not, and Enter. The app has
/// something for the first two, and takes F5 if `takes`. Gives what the app heard, how often the item was chosen, and
/// how many windows of menus were made and destroyed.
fn with_a_menu(popups: bool, takes: bool) -> (Vec<&'static str>, u32, (usize, usize)) {
    let heard = Heard::default();
    let chosen = Rc::new(Cell::new(0));
    let count = chosen.clone();
    let view = MenuButton::new("File", move || {
        let count = count.clone();

        Menu::new()
            .child(MenuItem::new("Open", move || count.set(count.get() + 1)))
            .into_view()
    })
    .into_view();

    let windows = run_where(
        popups,
        |app| {
            app.on_key(on(&heard, Key::Down, "app Down", true))
                .on_key(on(&heard, Key::Function(5), "app F5", takes));
        },
        view,
        move |turn, control| match turn {
            6 => click(control, WINDOW, MIDDLE),
            12 => control.send(key(Key::Down)),
            14 => {
                control.send(key(Key::Function(5)));
                control.send(key(Key::Enter));
            }
            _ => {}
        },
    );
    let heard = heard.borrow().clone();

    (heard, chosen.get(), windows)
}

#[test]
fn a_menu_has_the_keys_it_uses_first_and_one_that_the_app_takes_closes_it() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();

    // One that the app only looks at leaves the menu as it is, for Enter to choose from.
    assert_eq!(with_a_menu(true, false), (vec!["app F5"], 1, (1, 1)));
    assert_eq!(with_a_menu(false, false), (vec!["app F5"], 1, (0, 0)));

    // The menu went with the shortcut. Enter is for its button again, which opens the menu a second time.
    assert_eq!(with_a_menu(true, true), (vec!["app F5"], 0, (2, 1)));
    assert_eq!(with_a_menu(false, true), (vec!["app F5"], 0, (0, 0)));
}

/// Opens a menu, or a popover, from a view that does `close`, and presses the keys of commands for that view and for
/// everywhere. Gives the commands that were done and how many windows of what floats were made and destroyed.
fn shortcuts_over(popups: bool, menu: bool) -> (Vec<&'static str>, (usize, usize)) {
    let heard = Heard::default();
    let shown = State::new(false);
    let does = |command: &'static str, name: &'static str| {
        let heard = heard.clone();

        move |asked: &str| {
            let is = asked == command;

            if is {
                heard.borrow_mut().push(name);
            }

            is
        }
    };
    let opener = if menu {
        MenuButton::new("File", || {
            Menu::new().child(MenuItem::new("Open", || {})).into_view()
        })
        .into_view()
    } else {
        Rectangle
            .fill(Color::hex(0xFF3B30))
            .frame(50.0, 20.0)
            .floating(
                shown.binding(),
                || {
                    TextField::new("Name", State::new(String::new()))
                        .frame(100.0, 24.0)
                        .key_context("popover")
                },
                FloatingOptions::default(),
            )
            .into_view()
    };
    let view = opener
        .key_context("editor")
        .on_commands(does("close", "view closes"));
    let keymap = Keymap::new();
    let bind = |keys: &str, command: &'static str| {
        KeyBinding::new(keys.parse::<KeySequence>().unwrap(), command)
    };

    keymap.set_defaults(vec![
        bind("ctrl-w", "close").context("editor".parse().unwrap()),
        bind("ctrl-n", "new"),
        bind("ctrl-n", "nothing does this").context("popover".parse().unwrap()),
    ]);

    let windows = run_where(
        popups,
        |app| {
            app.keymap(&keymap).on_commands(does("new", "app makes"));
        },
        view,
        move |turn, control| {
            let with_control = |letter| {
                let modifiers = elg_app::Modifiers {
                    control: true,
                    ..Default::default()
                };

                Event::Input {
                    window: WINDOW,
                    event: InputEvent::Key {
                        pressed: true,
                        key: Key::Letter(letter),
                        modifiers,
                        repeat: false,
                    },
                }
            };

            match turn {
                2 if !menu => shown.set(true),
                // Into the field of the popover.
                6 if !menu => control.send(key(Key::Tab)),
                4 if menu => click(control, WINDOW, MIDDLE),
                10 => control.send(with_control('N')),
                // A menu went with that.
                14 if menu => click(control, WINDOW, MIDDLE),
                20 => control.send(with_control('W')),
                _ => {}
            }
        },
    );

    (heard.take(), windows)
}

#[test]
fn shortcuts_work_while_a_popover_or_a_menu_is_open_and_are_for_the_view_that_opened_it_too() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let both = vec!["app makes", "view closes"];

    assert_eq!(shortcuts_over(true, false), (both.clone(), (1, 0)));
    assert_eq!(shortcuts_over(false, false), (both.clone(), (0, 0)));
    // Each of them closes the menu that is open.
    assert_eq!(shortcuts_over(true, true), (both.clone(), (2, 2)));
    assert_eq!(shortcuts_over(false, true), (both, (0, 0)));
}

#[test]
fn what_is_chosen_in_a_bar_that_the_window_draws_is_for_the_view_that_had_focus() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();

    for popups in [true, false] {
        let heard = Heard::default();
        let (noted, keyed) = (heard.clone(), heard.clone());
        let view = Rectangle
            .fill(Color::hex(0xFF3B30))
            .frame(100.0, 24.0)
            .focusable(true)
            .on_command("clear", move || noted.borrow_mut().push("clears"))
            .on_key(on(&keyed, Key::Letter('C'), "copies", true));

        run_where(
            popups,
            |app| {
                app.menu_bar(vec![
                    MenuBarItem::new("File").submenu([MenuBarItem::new("Clear").command("clear")]),
                    MenuBarItem::new("Edit").submenu([MenuBarItem::of_role(MenuRole::Copy)]),
                ]);
            },
            view,
            |turn, control| {
                match turn {
                    // In the middle of what the bar leaves.
                    4 => click(control, WINDOW, (200.0, 165.0)),
                    // The first menu, and its first item with Down and Enter.
                    6 => click(control, WINDOW, (15.0, 10.0)),
                    // The second one.
                    16 => click(control, WINDOW, (55.0, 10.0)),
                    _ => {}
                }

                if matches!(turn, 11 | 21) {
                    control.send(key(Key::Down));
                    control.send(key(Key::Enter));
                }
            },
        );

        assert_eq!(
            *heard.borrow(),
            ["clears", "copies"],
            "menus are windows: {popups}"
        );
    }
}

#[test]
fn an_app_has_its_menus_where_it_wants_them_though_the_system_would_show_them() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();

    for (placement, own_place) in [
        (MenuBarPlacement::InWindow, false),
        (MenuBarPlacement::Hidden, true),
    ] {
        let mut h = Harness::new();
        let ran = Rc::new(Cell::new(0));
        let (counted, handle) = (ran.clone(), h.app.handle());
        let control = h.control.clone();
        let content: View = if own_place {
            // At the bottom, in the middle.
            VStack::new()
                .spacing(0.0)
                .child(Rectangle.frame(400.0, 270.0))
                .child(MenuBarView::new())
                .into_view()
        } else {
            Rectangle.fill(Color::hex(0xFF3B30)).into_view()
        };

        h.control.shows_menus.set(true);
        h.app.set_fonts(test_fonts());
        h.app.standard_menus(false).menu_bar_placement(placement);
        h.app.menu_bar(vec![MenuBarItem::new("File").submenu([
            MenuBarItem::new("Say").action(move || {
                counted.set(counted.get() + 1);
                handle.quit();
            }),
        ])]);
        h.control.send(Event::Wake);
        h.app.window(
            WindowDesc::new("Menus").size(400, 300),
            Scripted {
                inner: ViewContent::new(content),
                turns: 0,
                act: Box::new(move |turn| {
                    match turn {
                        6 if own_place => click(&control, WINDOW, (200.0, 285.0)),
                        6 => click(&control, WINDOW, (15.0, 10.0)),
                        14 => {
                            control.send(key(Key::Down));
                            control.send(key(Key::Enter));
                        }
                        40 => control.send(Event::Quit),
                        _ => {}
                    }

                    control.send(Event::Wake);
                }),
            },
        );
        h.run().expect("the run ends well");

        assert_eq!(ran.get(), 1, "{placement:?}");
        assert!(
            h.control
                .menus
                .borrow()
                .iter()
                .all(|(_, menus)| menus.is_empty()),
            "{placement:?}: the system has the menus too"
        );
    }
}

#[test]
fn a_letter_that_is_a_shortcut_where_text_is_typed_is_not_typed() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let heard = Heard::default();
    let text = State::new(String::new());
    let noted = heard.clone();
    let view = TextField::new("Name", text)
        .frame(200.0, 24.0)
        .plain_shortcuts(true)
        .on_command("delete", move || noted.borrow_mut().push("deletes"));
    let keymap = Keymap::new();

    keymap.set_defaults(vec![KeyBinding::new(
        "x x".parse::<KeySequence>().unwrap(),
        "delete",
    )]);
    run(
        |app| {
            app.keymap(&keymap);
        },
        view,
        |turn, control| match turn {
            6 => click(control, WINDOW, MIDDLE),
            10 => {
                for letter in ['X', 'X', 'Y'] {
                    control.send(key(Key::Letter(letter)));
                    control.send(typed(&letter.to_string()));
                }
            }
            _ => {}
        },
    );

    assert_eq!(*heard.borrow(), ["deletes"]);
    assert_eq!(text.get(), "Y");
}

#[test]
fn a_press_that_no_view_takes_comes_to_the_app_from_every_window_and_so_does_the_wheel() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let presses = Rc::new(RefCell::new(Vec::new()));
    let scrolls = Rc::new(Cell::new(0));
    let shown = State::new(false);
    let view = Rectangle
        .fill(Color::hex(0xFF3B30))
        .frame(50.0, 20.0)
        .on_pointer(|event| event.kind == PointerKind::Down)
        .floating(
            shown.binding(),
            || Rectangle.fill(Color::hex(0x34C759)).frame(100.0, 24.0),
            FloatingOptions::default(),
        );
    let (noted, scrolled) = (presses.clone(), scrolls.clone());

    run(
        |app| {
            let (noted, scrolled) = (noted.clone(), scrolled.clone());

            app.on_pointer(move |event| {
                if event.kind == PointerKind::Down {
                    noted
                        .borrow_mut()
                        .push((event.location.x, event.location.y));
                }

                false
            })
            .on_scroll(move |_| {
                scrolled.set(scrolled.get() + 1);

                false
            });
        },
        view,
        move |turn, control| match turn {
            // Where no view is, and then on one that takes it.
            4 => {
                click(control, WINDOW, (10.0, 20.0));
                click(control, WINDOW, MIDDLE);
                control.send(Event::Input {
                    window: WINDOW,
                    event: InputEvent::Scroll {
                        position: (10.0, 20.0),
                        dx: 0.0,
                        dy: 5.0,
                        precise: true,
                        phase: elg_app::GesturePhase::Changed,
                        momentum: false,
                        time: 0.0,
                        modifiers: elg_app::Modifiers::default(),
                    },
                });
            }
            8 => shown.set(true),
            14 => click(control, POPUP, (64.0, 26.0)),
            _ => {}
        },
    );

    assert_eq!(*presses.borrow(), [(10.0, 20.0), (64.0, 26.0)]);
    assert_eq!(scrolls.get(), 1);
}

#[test]
fn the_app_hears_from_a_popup_whose_view_is_disabled() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let heard = Heard::default();
    let shown = State::new(false);
    let in_it = heard.clone();
    let view = Rectangle
        .fill(Color::hex(0xFF3B30))
        .frame(50.0, 20.0)
        .floating(
            shown.binding(),
            move || {
                Rectangle
                    .fill(Color::hex(0x34C759))
                    .frame(100.0, 24.0)
                    .on_key(on(&in_it, Key::Function(5), "in it", false))
            },
            FloatingOptions::default(),
        )
        .disabled(true);

    run(
        |app| {
            app.on_key_capture(on(&heard, Key::Function(5), "app first", false))
                .on_key(on(&heard, Key::Function(5), "app", false));
        },
        view,
        move |turn, control| match turn {
            2 => shown.set(true),
            12 => control.send(Event::Input {
                window: POPUP,
                event: InputEvent::Key {
                    pressed: true,
                    key: Key::Function(5),
                    modifiers: elg_app::Modifiers::default(),
                    repeat: false,
                },
            }),
            _ => {}
        },
    );

    // What is in the popup is disabled as its view is.
    assert_eq!(*heard.borrow(), ["app first", "app"]);
}

#[test]
fn what_the_app_hears_of_the_pointer_first_reaches_no_view_if_it_takes_it() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let heard = Heard::default();
    let note = |name| {
        let heard = heard.clone();

        move || heard.borrow_mut().push(name)
    };
    let (viewed, scrolled) = (note("view pressed"), note("view scrolled"));
    let view = Rectangle
        .fill(Color::hex(0xDDDDDD))
        .on_pointer(move |event| {
            let down = event.kind == PointerKind::Down;

            if down {
                viewed();
            }

            down
        })
        .on_scroll(move |_| {
            scrolled();

            true
        });
    let wheel = |x| Event::Input {
        window: WINDOW,
        event: InputEvent::Scroll {
            position: (x, 20.0),
            dx: 0.0,
            dy: 5.0,
            precise: true,
            // Each is a gesture of its own.
            phase: elg_app::GesturePhase::Began,
            momentum: false,
            time: 0.0,
            modifiers: elg_app::Modifiers::default(),
        },
    };

    run(
        |app| {
            let (pressed, scrolled) = (note("app pressed"), note("app scrolled"));

            // It takes what is on the left.
            app.on_pointer_capture(move |event| {
                if event.kind == PointerKind::Down {
                    pressed();
                }

                event.kind == PointerKind::Down && event.location.x < 200.0
            })
            .on_scroll_capture(move |event| {
                scrolled();

                event.location.x < 200.0
            });
        },
        view,
        move |turn, control| match turn {
            4 => click(control, WINDOW, (10.0, 20.0)),
            6 => click(control, WINDOW, (300.0, 20.0)),
            8 => control.send(wheel(10.0)),
            10 => control.send(wheel(300.0)),
            _ => {}
        },
    );

    assert_eq!(
        *heard.borrow(),
        [
            "app pressed",
            "app pressed",
            "view pressed",
            "app scrolled",
            "app scrolled",
            "view scrolled"
        ]
    );
}

#[test]
fn an_app_hears_of_the_keys_of_all_its_windows() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let heard = Heard::default();
    let shown = Rectangle.fill(Color::hex(0xDDDDDD));

    run(
        |app| {
            app.on_key(on(&heard, Key::Function(5), "app", true));
            app.window(
                WindowDesc::new("Other").size(200, 100),
                ViewContent::new(Rectangle.fill(Color::hex(0xEEEEEE)).into_view()),
            );
        },
        shown.into_view(),
        |turn, control| {
            if turn == 6 {
                for window in [WINDOW, WindowId(2)] {
                    control.send(Event::Input {
                        window,
                        event: InputEvent::Key {
                            pressed: true,
                            key: Key::Function(5),
                            modifiers: elg_app::Modifiers::default(),
                            repeat: false,
                        },
                    });
                }
            }
        },
    );

    assert_eq!(*heard.borrow(), ["app", "app"]);
}

fn send_drop(control: &Control, window: WindowId, event: elg_platform::DropEvent) {
    control.send(Event::Input {
        window,
        event: InputEvent::Drop(event),
    });
}

#[test]
fn app_on_drop_acts_as_a_fallback_across_windows_while_inner_views_win() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let inner_log = log.clone();
    let app_log = log.clone();

    // Inner drop zone is 100x100 centered in the 400x300 window -> x in [150, 250], y in [100, 200].
    let view = elg_ui::DropExt::on_drop_with(
        Rectangle.fill(Color::hex(0xDDDDDD)).frame(100.0, 100.0),
        move |o| {
            o.files(move |files, at| {
                inner_log.borrow_mut().push(format!(
                    "inner {} at {:.0},{:.0}",
                    files[0].display(),
                    at.x,
                    at.y
                ));
            })
        },
    );

    // Note: `set` registers "Second" before `run` registers "Events", so "Second" is WindowId(1)
    // and "Events" (holding `view`) is WindowId(2).
    const SECOND: WindowId = WindowId(1);
    const EVENTS: WindowId = WindowId(2);

    run(
        |app| {
            let app_log = app_log.clone();

            app.on_drop_with(move |o| {
                o.files(move |files, at| {
                    app_log.borrow_mut().push(format!(
                        "app {} at {:.0},{:.0}",
                        files[0].display(),
                        at.x,
                        at.y
                    ));
                })
            });
            app.window(
                WindowDesc::new("Second").size(200, 100),
                ViewContent::new(Rectangle.fill(Color::hex(0xEEEEEE)).into_view()),
            );
        },
        view,
        |turn, control| match turn {
            4 => {
                // Drop inside inner view -> inner wins with view-local coordinates (170-150, 130-100).
                send_drop(control, EVENTS, elg_platform::DropEvent::Begin);
                send_drop(
                    control,
                    EVENTS,
                    elg_platform::DropEvent::Position((170.0, 130.0)),
                );
                send_drop(
                    control,
                    EVENTS,
                    elg_platform::DropEvent::File("in.txt".into()),
                );
                send_drop(control, EVENTS, elg_platform::DropEvent::Complete);
            }
            8 => {
                // Drop outside inner view -> App::on_drop fallback with window coordinates.
                send_drop(control, EVENTS, elg_platform::DropEvent::Begin);
                send_drop(
                    control,
                    EVENTS,
                    elg_platform::DropEvent::Position((20.0, 30.0)),
                );
                send_drop(
                    control,
                    EVENTS,
                    elg_platform::DropEvent::File("bg.txt".into()),
                );
                send_drop(control, EVENTS, elg_platform::DropEvent::Complete);
            }
            12 => {
                // Drop on second window (no inner drop view) -> App::on_drop fallback.
                send_drop(control, SECOND, elg_platform::DropEvent::Begin);
                send_drop(
                    control,
                    SECOND,
                    elg_platform::DropEvent::Position((50.0, 40.0)),
                );
                send_drop(
                    control,
                    SECOND,
                    elg_platform::DropEvent::File("second.txt".into()),
                );
                send_drop(control, SECOND, elg_platform::DropEvent::Complete);
            }
            _ => {}
        },
    );

    assert_eq!(
        *log.borrow(),
        [
            "inner in.txt at 20,30",
            "app bg.txt at 20,30",
            "app second.txt at 50,40",
        ]
    );
}

#[test]
fn app_on_drop_with_empty_options_is_a_usage_error() {
    let app = App::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app.on_drop(elg_ui::DropOptions::new());
    }));

    assert!(result.is_err());
}

#[test]
fn window_dragging_files_state_tracks_file_drags_and_resets_on_cancel_and_drop() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let observed: Rc<RefCell<Vec<bool>>> = Rc::default();
    let observed_for_view = observed.clone();
    let overlay_dropped: Rc<RefCell<Vec<String>>> = Rc::default();
    let overlay_log = overlay_dropped.clone();

    let view = elg_ui::View::component(move || {
        let window = elg_ui::Environment::<elg_ui::WindowKey>::new();
        let window_for_effect = window.clone();
        let observed = observed_for_view.clone();
        let overlay_log = overlay_log.clone();

        elg_reactive::effect(move || {
            observed
                .borrow_mut()
                .push(window_for_effect.get().is_dragging_files());
        });

        let overlay =
            elg_ui::DropExt::on_drop_with(Rectangle.fill(Color::hex(0x3366FF)), move |o| {
                o.files(move |files, _| {
                    overlay_log
                        .borrow_mut()
                        .push(files[0].display().to_string());
                })
            });

        elg_ui::ZStack::new()
            .child(Rectangle.fill(Color::hex(0xEEEEEE)))
            .child(elg_ui::If::new(
                move || window.get().is_dragging_files(),
                overlay,
            ))
            .into_view()
    });

    run(
        |_| {},
        view,
        |turn, control| match turn {
            4 => {
                // Text-only drag does not set is_dragging_files.
                send_drop(control, WINDOW, elg_platform::DropEvent::Begin);
                send_drop(
                    control,
                    WINDOW,
                    elg_platform::DropEvent::Kinds {
                        files: false,
                        text: true,
                    },
                );
                send_drop(control, WINDOW, elg_platform::DropEvent::Cancelled);
            }
            6 => {
                // File drag enters (Web-style Kinds before drop) -> true.
                send_drop(control, WINDOW, elg_platform::DropEvent::Begin);
                send_drop(
                    control,
                    WINDOW,
                    elg_platform::DropEvent::Kinds {
                        files: true,
                        text: false,
                    },
                );
                send_drop(
                    control,
                    WINDOW,
                    elg_platform::DropEvent::Position((100.0, 100.0)),
                );
            }
            10 => {
                // Cancel resets to false.
                send_drop(control, WINDOW, elg_platform::DropEvent::Cancelled);
            }
            14 => {
                // Desktop-style file drag enters -> mounts reactive overlay!
                send_drop(control, WINDOW, elg_platform::DropEvent::Begin);
                send_drop(
                    control,
                    WINDOW,
                    elg_platform::DropEvent::Position((100.0, 100.0)),
                );
                send_drop(
                    control,
                    WINDOW,
                    elg_platform::DropEvent::File("dropped.txt".into()),
                );
            }
            18 => {
                // Dropping without moving delivers to the newly mounted overlay and resets to false.
                send_drop(control, WINDOW, elg_platform::DropEvent::Complete);
            }
            _ => {}
        },
    );

    // Initial false -> true (Kinds) -> false (Cancelled) -> true (File) -> false (Complete).
    assert_eq!(*observed.borrow(), [false, true, false, true, false]);
    assert_eq!(*overlay_dropped.borrow(), ["dropped.txt"]);
}

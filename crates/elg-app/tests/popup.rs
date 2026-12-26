//! Content that floats for the screen is shown in a window of its own where the platform has
//! them: put by what it is near, away when it closes, and gone with the window it is near.

mod common;

use common::*;
use elg_app::{
    AppHandle, Built, FrameRequest, InputEvent, ViewContent, WindowContent, WindowDesc,
    WindowHandle,
};
use elg_paint::Color;
use elg_platform::Event;
use elg_reactive::State;
use elg_ui::{ContextMenuExt, FloatingOverflow, PopoverExt};
use elg_ui::{
    EffectsExt, EventExt, FloatingExt, FloatingOptions, IntoView, Rectangle, ShapeExt, ViewExt,
    ZStack,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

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
}

fn view(shown: &State<bool>) -> elg_ui::View {
    Rectangle
        .fill(Color::hex(0xFF3B30))
        .frame(50.0, 20.0)
        .floating(
            shown.binding(),
            || Rectangle.fill(Color::hex(0x0A84FF)).frame(80.0, 40.0),
            FloatingOptions::default(),
        )
        .into_view()
}

#[test]
fn content_for_the_screen_gets_a_window_by_its_view_and_loses_it_when_it_closes() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let shown = State::new(false);
    let toggle = shown;
    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let seen: Rc<RefCell<Vec<(usize, usize, usize)>>> = Rc::default();
    let noted = seen.clone();

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    // The loop idles until something happens: one wake gets the script going.
    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Popups").size(400, 300),
        Scripted {
            inner: ViewContent::new(view(&shown)),
            turns: 0,
            act: Box::new(move |turn| match turn {
                2 => {
                    toggle.set(true);
                    log.send(Event::Wake);
                }
                6 => {
                    // Made by then, and put by the view.
                    noted.borrow_mut().push((
                        log.popup_windows.borrow().len(),
                        log.popup_frames.borrow().len(),
                        log.destroyed.borrow().len(),
                    ));
                    toggle.set(false);
                    log.send(Event::Wake);
                }
                10 => {
                    noted.borrow_mut().push((
                        log.popup_windows.borrow().len(),
                        log.popup_frames.borrow().len(),
                        log.destroyed.borrow().len(),
                    ));
                    handle.quit();
                }
                _ => log.send(Event::Wake),
            }),
        },
    );

    h.run().expect("the run ends well");

    // Made and put when it opened, and destroyed when the view closed it.
    assert_eq!(*seen.borrow(), [(1, 1, 0), (1, 1, 1)]);

    let windows = h.control.popup_windows.borrow();
    let (popup, spec) = windows[0];
    let frames = h.control.popup_frames.borrow();
    let (put, (x, y, width, height)) = frames[0];

    assert_eq!(spec.parent, elg_platform::WindowId(1));
    assert_eq!(put, popup);

    // The panel is 80 by 40 with 14 points of room around it, by the view: centred under it.
    assert_eq!((width, height), (108.0, 68.0));
    assert!(x < 200.0 && y > 100.0, "{:?}", (x, y));
}

#[test]
fn opening_and_closing_a_popup_over_and_over_keeps_no_reactive_state_behind() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let shown = State::new(false);
    let toggle = shown;
    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let counts: Rc<RefCell<Vec<usize>>> = Rc::default();
    let noted = counts.clone();

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(20));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Popups").size(400, 300),
        Scripted {
            inner: ViewContent::new(view(&shown)),
            turns: 0,
            act: Box::new(move |turn| {
                // Open on turn 2 of each round of eight and close on turn 6.
                match turn % 8 {
                    2 => toggle.set(true),
                    6 => toggle.set(false),
                    0 if turn % 40 == 0 => noted.borrow_mut().push(elg_reactive::live_handles()),
                    _ => {}
                }

                if turn == 8 * 31 {
                    handle.quit();
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    let counts = counts.borrow();

    // Thirty-one popups were opened and closed; what is held is the same at every check.
    assert!(counts.len() >= 5, "{counts:?}");
    assert!(
        counts.windows(2).all(|pair| pair[0] == pair[1]),
        "{counts:?}"
    );
    assert_eq!(h.control.popup_windows.borrow().len(), 31);
}

#[test]
fn where_the_platform_has_no_popups_content_for_the_screen_is_drawn_in_the_window() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let mut h = Harness::new();

    h.app.set_fonts(test_fonts());

    let shown = State::new(true);
    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("No popups").size(400, 300),
        Scripted {
            inner: ViewContent::new(view(&shown)),
            turns: 0,
            act: Box::new(move |turn| match turn {
                5 => handle.quit(),
                _ => log.send(Event::Wake),
            }),
        },
    );

    h.run().expect("the run ends well");

    assert!(h.control.popup_windows.borrow().is_empty());
}

/// Opens the popup at the second turn, does `dismiss` at the sixth, and says what was left at the
/// tenth: whether the binding is still true, and how many windows were destroyed.
fn dismissed_by(dismiss: impl Fn(&Control) + 'static) -> (bool, usize) {
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let shown = State::new(false);
    let toggle = shown;
    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let left: Rc<RefCell<(bool, usize)>> = Rc::default();
    let noted = left.clone();
    let reading = shown;

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Popups").size(400, 300),
        Scripted {
            inner: ViewContent::new(view(&shown)),
            turns: 0,
            act: Box::new(move |turn| {
                match turn {
                    2 => toggle.set(true),
                    6 => dismiss(&log),
                    10 => {
                        *noted.borrow_mut() = (reading.get(), log.destroyed.borrow().len());
                        handle.quit();
                    }
                    _ => {}
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    left.take()
}

#[test]
fn a_press_in_the_window_outside_the_popup_closes_it_and_so_does_escape() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let window = elg_platform::WindowId(1);

    let (shown, destroyed) = dismissed_by(move |control| {
        control.send(Event::Input {
            window,
            event: InputEvent::PointerButton {
                pressed: true,
                position: (5.0, 5.0),
                button: elg_app::PointerButton::Left,
                clicks: 1,
                modifiers: elg_app::Modifiers::default(),
                source: elg_app::PointerSource::Mouse,
            },
        });
    });

    assert!(!shown, "the binding went false");
    assert_eq!(destroyed, 1, "the window went");

    let (shown, destroyed) = dismissed_by(move |control| {
        control.send(Event::Input {
            window,
            event: InputEvent::Key {
                pressed: true,
                key: elg_app::Key::Escape,
                modifiers: elg_app::Modifiers::default(),
                repeat: false,
            },
        });
    });

    assert!(!shown);
    assert_eq!(destroyed, 1);
}

/// What the window and the platform came to, when a popup is closed by what the platform says.
#[test]
fn the_press_that_closes_a_popup_does_not_click_what_is_under_it_and_losing_focus_closes_it() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let window = elg_platform::WindowId(1);
    let press = move |pressed: bool| Event::Input {
        window,
        event: InputEvent::PointerButton {
            pressed,
            position: (5.0, 5.0),
            button: elg_app::PointerButton::Left,
            clicks: 1,
            modifiers: elg_app::Modifiers::default(),
            source: elg_app::PointerSource::Mouse,
        },
    };
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let shown = State::new(false);
    let clicks = Rc::new(std::cell::Cell::new(0));
    let counted = clicks.clone();

    // Something to click over the whole window, and the popover from a view in it.
    let content = ZStack::new()
        .child(
            Rectangle
                .fill(Color::hex(0xDDDDDD))
                .on_click(move |_| counted.set(counted.get() + 1)),
        )
        .child(view(&shown))
        .into_view();
    let toggle = shown;
    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let seen: Rc<RefCell<Vec<(u32, bool, usize)>>> = Rc::default();
    let noted = seen.clone();
    let reading = shown;
    let counting = clicks.clone();

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Popups").size(400, 300),
        Scripted {
            inner: ViewContent::new(content),
            turns: 0,
            act: Box::new(move |turn| {
                match turn {
                    2 => {
                        toggle.set(true);
                        log.send(Event::FocusChanged {
                            window,
                            focused: true,
                        });
                    }
                    6 => {
                        log.send(press(true));
                        log.send(press(false));
                    }
                    10 => {
                        noted.borrow_mut().push((
                            counting.get(),
                            reading.get(),
                            log.destroyed.borrow().len(),
                        ));
                        toggle.set(true);
                    }
                    14 => {
                        // Opened again, and the user goes to another application.
                        log.send(Event::FocusChanged {
                            window,
                            focused: false,
                        });
                    }
                    18 => {
                        noted.borrow_mut().push((
                            counting.get(),
                            reading.get(),
                            log.destroyed.borrow().len(),
                        ));
                        handle.quit();
                    }
                    _ => {}
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    // The press went to the popup's closing and not to the click handler under it; and the
    // popup that was opened again is closed by the focus going.
    assert_eq!(*seen.borrow(), [(0, false, 1), (0, false, 2)]);
}

#[test]
fn a_press_in_the_room_around_a_popups_panel_is_outside_it_and_one_in_the_panel_is_not() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let press_in_popup = |at: (f32, f32)| {
        move |control: &Control| {
            control.send(Event::Input {
                // The popup is the second window.
                window: elg_platform::WindowId(2),
                event: InputEvent::PointerButton {
                    pressed: true,
                    position: at,
                    button: elg_app::PointerButton::Left,
                    clicks: 1,
                    modifiers: elg_app::Modifiers::default(),
                    source: elg_app::PointerSource::Mouse,
                },
            });
        }
    };

    // The panel is 80 by 40 in a window of 108 by 68: 54, 34 is in it, and 5, 5 is not.
    let (shown, destroyed) = dismissed_by(press_in_popup((54.0, 34.0)));

    assert!(shown, "a press in the panel leaves it open");
    assert_eq!(destroyed, 0);

    let (shown, destroyed) = dismissed_by(press_in_popup((5.0, 5.0)));

    assert!(!shown, "a press around the panel closes it");
    assert_eq!(destroyed, 1);
}

/// A menu button in a window of 400 by 300, whose menu has two items that count what they run.
fn menu_view(chosen: &Rc<std::cell::Cell<u32>>) -> elg_ui::View {
    let (first, second) = (chosen.clone(), chosen.clone());

    elg_ui::MenuButton::new("File", move || {
        let (first, second) = (first.clone(), second.clone());

        elg_ui::Menu::new()
            .child(elg_ui::MenuItem::new("A", move || {
                first.set(first.get() + 1)
            }))
            .child(elg_ui::MenuItem::new("B", move || {
                second.set(second.get() + 10)
            }))
            .into_view()
    })
    .into_view()
}

fn key(window: elg_platform::WindowId, key: elg_app::Key) -> Event {
    Event::Input {
        window,
        event: InputEvent::Key {
            pressed: true,
            key,
            modifiers: elg_app::Modifiers::default(),
            repeat: false,
        },
    }
}

fn pointer(window: elg_platform::WindowId, pressed: bool, at: (f32, f32)) -> Event {
    Event::Input {
        window,
        event: InputEvent::PointerButton {
            pressed,
            position: at,
            button: elg_app::PointerButton::Left,
            clicks: 1,
            modifiers: elg_app::Modifiers::default(),
            source: elg_app::PointerSource::Mouse,
        },
    }
}

/// Opens the menu of a button by a click at the sixth turn, runs `act` at the fourteenth, and gives
/// what had been done by the twentieth: what the items ran, and how many windows of popups were made
/// and destroyed.
fn with_menu_open(act: impl Fn(&Control) + 'static) -> (u32, usize, usize) {
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let chosen = Rc::new(std::cell::Cell::new(0));
    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let left: Rc<RefCell<(u32, usize, usize)>> = Rc::default();
    let noted = left.clone();
    let counted = chosen.clone();
    let view = menu_view(&chosen);
    let window = elg_platform::WindowId(1);

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Menus").size(400, 300),
        Scripted {
            inner: ViewContent::new(view),
            turns: 0,
            act: Box::new(move |turn| {
                match turn {
                    // The button is in the middle of the window.
                    6 => {
                        log.send(pointer(window, true, (200.0, 150.0)));
                        log.send(pointer(window, false, (200.0, 150.0)));
                    }
                    14 => act(&log),
                    20 => {
                        *noted.borrow_mut() = (
                            counted.get(),
                            log.popup_windows.borrow().len(),
                            log.destroyed.borrow().len(),
                        );
                        handle.quit();
                    }
                    _ => {}
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    left.take()
}

#[test]
fn a_menu_is_a_popup_that_is_given_the_keys_and_closes_when_an_item_is_chosen() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();

    // Down moves to the first item, Enter chooses it: it runs, and the menu goes.
    let (chosen, made, destroyed) = with_menu_open(|control| {
        control.send(key(elg_platform::WindowId(1), elg_app::Key::Down));
        control.send(key(elg_platform::WindowId(1), elg_app::Key::Enter));
    });

    assert_eq!(made, 1, "the menu is a window of its own");
    assert_eq!(chosen, 1);
    assert_eq!(destroyed, 1);
}

#[test]
fn escape_closes_a_menu_and_a_press_in_the_window_closes_it_without_reaching_what_is_under() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let window = elg_platform::WindowId(1);

    let (chosen, made, destroyed) = with_menu_open(move |control| {
        control.send(key(window, elg_app::Key::Escape));
    });

    assert_eq!((chosen, made, destroyed), (0, 1, 1));

    // A press on the button again would open the menu again, if it reached it.
    let (chosen, made, destroyed) = with_menu_open(move |control| {
        control.send(pointer(window, true, (200.0, 150.0)));
        control.send(pointer(window, false, (200.0, 150.0)));
    });

    assert_eq!((chosen, made, destroyed), (0, 1, 1));
}

#[test]
fn a_menu_stays_open_when_the_parent_is_redrawn_or_focus_goes_from_it_to_the_menu() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let (parent, menu) = (elg_platform::WindowId(1), elg_platform::WindowId(2));

    // What a window system does as the pointer goes into the menu: the window is exposed, and focus
    // goes from the window to the menu in the same breath.
    let (chosen, made, destroyed) = with_menu_open(move |control| {
        control.send(Event::FocusChanged {
            window: parent,
            focused: true,
        });
        control.send(Event::Exposed(parent));
        control.send(Event::FocusChanged {
            window: parent,
            focused: false,
        });
        control.send(Event::FocusChanged {
            window: menu,
            focused: true,
        });
    });

    assert_eq!((chosen, made, destroyed), (0, 1, 0));
}

#[test]
fn a_context_menu_near_the_edge_of_the_window_reaches_past_it() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let window = elg_platform::WindowId(1);
    let view = Rectangle.fill(Color::hex(0xDDDDDD)).context_menu(|| {
        elg_ui::Menu::new()
            .child(elg_ui::MenuItem::new("Copy", || {}))
            .into_view()
    });

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Context").size(400, 300),
        Scripted {
            inner: ViewContent::new(view),
            turns: 0,
            act: Box::new(move |turn| {
                match turn {
                    // A right press and release near the bottom right corner.
                    6 => {
                        for pressed in [true, false] {
                            log.send(Event::Input {
                                window,
                                event: InputEvent::PointerButton {
                                    pressed,
                                    position: (390.0, 290.0),
                                    button: elg_app::PointerButton::Right,
                                    clicks: 1,
                                    modifiers: elg_app::Modifiers::default(),
                                    source: elg_app::PointerSource::Mouse,
                                },
                            });
                        }
                    }
                    12 => handle.quit(),
                    _ => {}
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    let frames = h.control.popup_frames.borrow();
    let (_, (x, y, width, height)) = frames.last().copied().expect("the menu was put");

    // The display is 800 by 600: the menu is not made to fit the window of the app, and it is by the
    // pointer, on the side that has room.
    assert!(
        x + width > 400.0 || y + height > 300.0,
        "{:?}",
        (x, y, width, height)
    );
    assert!(x + width <= 800.0 && y + height <= 600.0);
}

/// Opens the menu of a row in a list that scrolls, and scrolls the list by 30 points and then far. Gives where the menu
/// was put, and the turn at which its window was gone, if it was.
fn menu_of_a_row_that_scrolls() -> (Vec<(f32, f32)>, Option<usize>) {
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let went = Rc::new(Cell::new(None));
    let noted = went.clone();
    let window = elg_platform::WindowId(1);
    let row = Rectangle
        .fill(Color::hex(0xDDDDDD))
        .frame(400.0, 200.0)
        .context_menu(|| elg_ui::MenuItem::new("Copy", || {}).into_view());
    let list = elg_ui::ScrollView::new(
        elg_ui::VStack::new()
            .spacing(0.0)
            .child(row)
            .child(Rectangle.fill(Color::hex(0xFF3B30)).frame(400.0, 2000.0)),
    );

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Row").size(400, 300),
        Scripted {
            inner: ViewContent::new(list.into_view()),
            turns: 0,
            act: Box::new(move |turn| {
                let scroll = |dy| {
                    log.send(Event::Input {
                        window,
                        event: InputEvent::Scroll {
                            position: (390.0, 290.0),
                            dx: 0.0,
                            dy,
                            precise: true,
                            phase: elg_platform::GesturePhase::None,
                            momentum: false,
                            time: 0.0,
                            modifiers: elg_app::Modifiers::default(),
                        },
                    });
                };

                match turn {
                    6 => {
                        for pressed in [true, false] {
                            log.send(Event::Input {
                                window,
                                event: InputEvent::PointerButton {
                                    pressed,
                                    position: (60.0, 150.0),
                                    button: elg_app::PointerButton::Right,
                                    clicks: 1,
                                    modifiers: elg_app::Modifiers::default(),
                                    source: elg_app::PointerSource::Mouse,
                                },
                            });
                        }
                    }
                    16 => scroll(30.0),
                    26 => scroll(170.0),
                    40 => handle.quit(),
                    _ => {}
                }

                if noted.get().is_none() && !log.destroyed.borrow().is_empty() {
                    noted.set(Some(turn));
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    let mut places: Vec<(f32, f32)> = h
        .control
        .popup_frames
        .borrow()
        .iter()
        .map(|(_, (x, y, _, _))| (*x, *y))
        .collect();

    places.dedup();

    (places, went.get())
}

#[test]
fn the_window_of_a_menu_moves_with_the_row_it_was_opened_on_and_goes_once_that_is_out_of_sight() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let (places, went) = menu_of_a_row_that_scrolls();
    let (opened, moved) = (places[0], places[1]);

    assert_eq!(moved, (opened.0, opened.1 - 30.0), "{places:?}");
    assert!(went.is_some_and(|turn| turn > 26), "{went:?}");
}

/// Where the window of a popover with `overflow` ends on a display of 600 points of height, while there is room for it
/// below its view and after that moved to where there is only room above.
fn ends_of_a_popover_that_moves_down(overflow: FloatingOverflow) -> (f32, f32) {
    let mut h = Harness::new();

    h.control.popups_supported.set(true);

    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let at = State::new(100.0);
    let before = Rc::new(Cell::new(None));
    let seen = before.clone();
    let ends = |control: &Control| {
        let frames = control.popup_frames.borrow();
        let (_, (_, y, _, height)) = frames.last().copied().expect("the popover was put");

        // Around the panel there is room for its shadow.
        y + height - 14.0
    };
    let view = Rectangle
        .fill(Color::hex(0xDDDDDD))
        .frame(50.0, 20.0)
        .popover_with(
            State::new(true),
            || {
                Rectangle
                    .fill(Color::hex(0xFF3B30))
                    .frame(80.0, 40.0)
                    .into_view()
            },
            move |options| options.padded(false).overflow(overflow),
        )
        .offset(0.0, move || at.get())
        .frame_flexible(
            elg_ui::FlexibleFrameOptions::default()
                .max_width(f32::INFINITY)
                .max_height(f32::INFINITY)
                .alignment(elg_geometry::Alignment::TOP),
        );

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Down").size(400, 600),
        Scripted {
            inner: ViewContent::new(view),
            turns: 0,
            act: Box::new(move |turn| {
                match turn {
                    10 => {
                        seen.set(Some(ends(&log)));
                        at.set(550.0);
                    }
                    20 => handle.quit(),
                    _ => {}
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    (before.get().expect("it was open"), ends(&h.control))
}

#[test]
fn the_window_of_a_popover_stops_at_the_edge_of_the_display_and_only_flips_when_it_may() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();

    assert_eq!(
        ends_of_a_popover_that_moves_down(FloatingOverflow::Clamp),
        (164.0, 600.0)
    );
    assert_eq!(
        ends_of_a_popover_that_moves_down(FloatingOverflow::Flip),
        (164.0, 546.0)
    );
}

/// What a scroll beside a popup did to the list that is behind it, and how many popups there were.
#[derive(Debug, Default, PartialEq)]
struct Behind {
    offset: f32,
    hovered: bool,
    opened: usize,
    closed: usize,
}

/// Opens what is in the middle of a window over a list by `open` at the sixth turn, scrolls the list beside it at the
/// fourteenth, and gives what came of it by the twentieth.
fn scrolled_behind(over: elg_ui::View, open: impl Fn(&Control) + 'static) -> Behind {
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let offset = State::new(0.0);
    let hovered = State::new(false);
    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let left: Rc<RefCell<Behind>> = Rc::default();
    let noted = left.clone();
    let window = elg_platform::WindowId(1);
    let list = Rectangle
        .fill(Color::hex(0xFF3B30))
        .frame(400.0, 300.0)
        // What scrolls is drawn again, and what is under the pointer is looked for again with that.
        .opacity(move || 1.0 - offset.get() / 100.0)
        .on_scroll(move |event: &elg_ui::ScrollEvent| {
            offset.set(offset.peek() + event.dy);

            true
        })
        .on_hover_change(move |inside| hovered.set(inside));

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Scrolls").size(400, 300),
        Scripted {
            inner: ViewContent::new(ZStack::new().child(list).child(over).into_view()),
            turns: 0,
            act: Box::new(move |turn| {
                match turn {
                    6 => open(&log),
                    14 => log.send(Event::Input {
                        window,
                        event: InputEvent::Scroll {
                            position: (20.0, 280.0),
                            dx: 0.0,
                            dy: 30.0,
                            precise: true,
                            phase: elg_platform::GesturePhase::None,
                            momentum: false,
                            time: 0.0,
                            modifiers: elg_app::Modifiers::default(),
                        },
                    }),
                    20 => {
                        *noted.borrow_mut() = Behind {
                            offset: offset.get(),
                            hovered: hovered.get(),
                            opened: log.popup_windows.borrow().len(),
                            closed: log.destroyed.borrow().len(),
                        };
                        handle.quit();
                    }
                    _ => {}
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    left.take()
}

#[test]
fn what_is_behind_a_popover_or_a_menu_with_a_window_of_its_own_scrolls() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let window = elg_platform::WindowId(1);
    let shown = State::new(false);

    let scrolled = Behind {
        offset: 30.0,
        hovered: false,
        opened: 1,
        closed: 0,
    };

    let popover = scrolled_behind(view(&shown), move |_| shown.set(true));

    assert_eq!(popover, scrolled);

    let menu = scrolled_behind(menu_view(&Rc::default()), move |control| {
        control.send(pointer(window, true, (200.0, 150.0)));
        control.send(pointer(window, false, (200.0, 150.0)));
    });

    assert_eq!(menu, scrolled);
}

#[test]
fn right_opens_a_submenu_as_a_popup_of_the_menu_and_left_closes_it() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let window = elg_platform::WindowId(1);
    let ran = Rc::new(std::cell::Cell::new(0));
    let counted = ran.clone();
    let view = elg_ui::MenuButton::new("File", move || {
        let counted = counted.clone();

        elg_ui::Menu::new()
            .child(elg_ui::Submenu::new("More", move || {
                let counted = counted.clone();

                elg_ui::Menu::new()
                    .child(elg_ui::MenuItem::new("Deep", move || {
                        counted.set(counted.get() + 1)
                    }))
                    .into_view()
            }))
            .into_view()
    })
    .into_view();
    let seen: Rc<RefCell<Vec<(usize, usize)>>> = Rc::default();
    let noted = seen.clone();

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Submenu").size(400, 300),
        Scripted {
            inner: ViewContent::new(view),
            turns: 0,
            act: Box::new(move |turn| {
                let note = |log: &Control| {
                    noted.borrow_mut().push((
                        log.popup_windows.borrow().len(),
                        log.destroyed.borrow().len(),
                    ));
                };

                match turn {
                    6 => {
                        log.send(pointer(window, true, (200.0, 150.0)));
                        log.send(pointer(window, false, (200.0, 150.0)));
                    }
                    // The first row is the submenu: Right opens it.
                    10 => {
                        log.send(key(window, elg_app::Key::Down));
                        log.send(key(window, elg_app::Key::Right));
                    }
                    16 => {
                        note(&log);
                        log.send(key(window, elg_app::Key::Left));
                    }
                    22 => {
                        note(&log);
                        handle.quit();
                    }
                    _ => {}
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    // Two windows were made, the submenu of the first; Left took the submenu away and not the menu.
    assert_eq!(*seen.borrow(), [(2, 0), (2, 1)]);

    let windows = h.control.popup_windows.borrow();

    assert_eq!(windows[1].1.parent, windows[0].0, "a popup of the menu");
}

#[test]
fn a_popup_goes_when_the_window_it_is_near_is_minimized_or_covered() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let (shown, destroyed) = dismissed_by(|control| {
        control.send(Event::VisibilityChanged {
            window: elg_platform::WindowId(1),
            visible: false,
        });
    });

    assert!(!shown, "the binding went false");
    assert_eq!(destroyed, 1);
}

#[test]
fn typing_in_a_popover_goes_to_its_field_though_the_window_near_it_has_the_keyboard() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let text = State::new(String::new());
    let shown = State::new(false);
    let (field, toggle) = (text, shown);
    let view = Rectangle
        .fill(Color::hex(0xFF3B30))
        .frame(50.0, 20.0)
        .floating(
            shown.binding(),
            move || elg_ui::TextField::new("Name", field).frame(100.0, 24.0),
            FloatingOptions::default(),
        )
        .into_view();
    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let window = elg_platform::WindowId(1);
    let popup = elg_platform::WindowId(2);

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Typing").size(400, 300),
        Scripted {
            inner: ViewContent::new(view),
            turns: 0,
            act: Box::new(move |turn| {
                match turn {
                    2 => toggle.set(true),
                    // A press in the field, which is in the middle of the popup, takes focus there.
                    8 => {
                        log.send(pointer(popup, true, (64.0, 26.0)));
                        log.send(pointer(popup, false, (64.0, 26.0)));
                    }
                    // And what is typed arrives at the window that has the keyboard.
                    14 => log.send(Event::Input {
                        window,
                        event: InputEvent::TextCommit("hi".into()),
                    }),
                    20 => handle.quit(),
                    _ => {}
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    assert_eq!(text.get(), "hi");

    // Text input was started in the window that has the keyboard, and not in the popup.
    let started = |id| {
        h.control
            .log(id)
            .text_input
            .borrow()
            .iter()
            .any(|entry| entry.starts_with("start"))
    };

    assert!(started(window));
    assert!(!started(popup));
}

/// What the hover of a view that has a popover open came to, at the three stretches of a run: the pointer was put at
/// `start` and the popover opened, the window was told that the pointer left, and the window was made `resized_to`.
#[derive(Debug, PartialEq)]
struct Hovers {
    before_the_leave: bool,
    after_the_leave: bool,
    after_the_resize: bool,
}

/// Runs a window with a view in its middle that says whether it is hovered, and a popover that it opens, which a press
/// outside closes: so one that makes the window under it modal.
fn hovers_under_a_popover(start: (f32, f32), resized_to: (u32, u32)) -> Hovers {
    let mut h = Harness::new();

    h.control.popups_supported.set(true);
    h.app.set_fonts(test_fonts());

    let hovered = State::new(false);
    let shown = State::new(false);
    let open = shown;
    let handle: AppHandle = h.app.handle();
    let log = h.control.clone();
    let send = h.control.sender();
    let window = elg_platform::WindowId(1);
    let seen: Rc<RefCell<Vec<bool>>> = Rc::default();
    let noted = seen.clone();
    let popups: Rc<Cell<usize>> = Rc::default();
    let counted = popups.clone();
    let moved = move |position: (f32, f32)| Event::Input {
        window,
        event: InputEvent::PointerMoved {
            position,
            modifiers: elg_app::Modifiers::default(),
            source: elg_app::PointerSource::Mouse,
        },
    };
    let content = Rectangle
        .fill(Color::hex(0xFF3B30))
        .frame(50.0, 20.0)
        .on_hover_change(move |inside| hovered.set(inside))
        .floating(
            shown.binding(),
            || Rectangle.fill(Color::hex(0x0A84FF)).frame(80.0, 40.0),
            FloatingOptions::default(),
        )
        .into_view();

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(30));
        send(Event::Quit);
    });

    h.control.send(Event::Wake);
    h.app.window(
        WindowDesc::new("Hover").size(400, 300),
        Scripted {
            inner: ViewContent::new(content),
            turns: 0,
            act: Box::new(move |turn| {
                match turn {
                    2 => log.send(moved(start)),
                    // The pointer is where it was put, and the popover opens.
                    6 => open.set(true),
                    // The popover is open: the pointer goes onto it, so it leaves this window.
                    12 => {
                        noted.borrow_mut().push(hovered.get());
                        counted.set(log.popup_windows.borrow().len());
                        log.send(Event::Input {
                            window,
                            event: InputEvent::PointerLeft,
                        });
                    }
                    // The view is in the middle of the window, and the window is another size.
                    18 => {
                        noted.borrow_mut().push(hovered.get());
                        log.resize(window, resized_to);
                    }
                    26 => {
                        noted.borrow_mut().push(hovered.get());
                        handle.quit();
                    }
                    _ => {}
                }

                log.send(Event::Wake);
            }),
        },
    );

    h.run().expect("the run ends well");

    let seen = seen.borrow();

    assert_eq!(seen.len(), 3, "the script ran to its end: {seen:?}");

    // The leave was told with the popover open: the window under a popup is what the filter is for.
    assert_eq!(popups.get(), 1, "the popover had a window of its own");

    Hovers {
        before_the_leave: seen[0],
        after_the_leave: seen[1],
        after_the_resize: seen[2],
    }
}

#[test]
fn a_view_under_an_open_popover_is_not_hovered_once_the_pointer_has_left_its_window() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();

    // The pointer is over the view as the popover opens, and then it goes onto the popover.
    let hovers = hovers_under_a_popover((200.0, 150.0), (400, 300));

    assert_eq!(
        hovers,
        Hovers {
            before_the_leave: true,
            after_the_leave: false,
            after_the_resize: false,
        }
    );
}

#[test]
fn a_window_under_an_open_popover_does_not_hover_from_where_the_pointer_was_as_it_is_resized() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();

    // The pointer is above the view, which is 20 points high in the middle of the window. A window 80 points
    // shorter puts the view's middle 40 points higher: the view slides under where the pointer was, though the
    // pointer has long left the window (a compositor that resizes the window by its edge sends no pointer events).
    let hovers = hovers_under_a_popover((200.0, 115.0), (400, 220));

    assert_eq!(
        hovers,
        Hovers {
            before_the_leave: false,
            after_the_leave: false,
            after_the_resize: false,
        }
    );
}

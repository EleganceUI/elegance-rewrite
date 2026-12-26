//! The events of all windows of an app, as handlers of the app hear them.

use crate::App;
use elg_ui::{DropExt, DropOptions, EventExt, KeyEvent, Keymap, PointerEvent, ScrollEvent, View};
use std::cell::RefCell;
use std::rc::Rc;

/// What an app does with the events of its windows. It is around what each of them shows, and so it hears of an event
/// before the views or after them, as a view hears of one that is for a view inside it.
#[derive(Clone, Default)]
pub struct AppEvents(Rc<Inner>);

#[derive(Default)]
struct Inner {
    around: RefCell<Vec<Around>>,
    keymap: RefCell<Option<Keymap>>,
}

/// Puts one handler around a view.
type Around = Rc<dyn Fn(View) -> View>;

impl AppEvents {
    /// Hears of events with `action` as `modifier` of a view does. It is one action for all windows.
    fn add<E: ?Sized + 'static>(
        &self,
        action: impl FnMut(&E) -> bool + 'static,
        modifier: impl Fn(View, Box<dyn FnMut(&E) -> bool>) -> View + 'static,
    ) {
        let action = Rc::new(RefCell::new(action));

        self.0.around.borrow_mut().push(Rc::new(move |view| {
            let action = action.clone();

            modifier(
                view,
                // An action that is running hears of nothing that it does itself.
                Box::new(move |event| {
                    action
                        .try_borrow_mut()
                        .is_ok_and(|mut action| action(event))
                }),
            )
        }));
    }

    /// `view` with the handlers of the app around it.
    pub(crate) fn around(&self, view: View) -> View {
        let around = self.0.around.borrow().clone();

        around.iter().fold(view, |view, add| add(view))
    }

    pub(crate) fn keymap(&self) -> Option<Keymap> {
        self.0.keymap.borrow().clone()
    }
}

/// `action` for events whose location is from the corner of the window, and not from that of what is in it.
fn pointer_in_window(
    mut action: impl FnMut(&PointerEvent) -> bool + 'static,
) -> impl FnMut(&PointerEvent) -> bool + 'static {
    move |event| {
        action(&PointerEvent {
            location: event.window_location,
            ..*event
        })
    }
}

/// The same for the wheel.
fn scroll_in_window(
    mut action: impl FnMut(&ScrollEvent) -> bool + 'static,
) -> impl FnMut(&ScrollEvent) -> bool + 'static {
    move |event| {
        action(&ScrollEvent {
            location: event.window_location,
            ..*event
        })
    }
}

/// Events of all windows: those of the app, and those that menus and popovers have for themselves. The handlers are
/// like those that a view has, as if the app were a view around all that a window shows. An event goes to the view that
/// it is for first and then on to the views around that one, and to the app if none of them took it. The handlers with
/// `capture` in their name hear of it before all views.
///
/// They are set before the app runs, and adding one while it does panics with a usage error. One that is added later is
/// outside of those added before.
impl App {
    /// The events, to add a handler to.
    fn events_to_set(&self) -> &AppEvents {
        if self.running.get() {
            elg_core::throw_usage(
                "App::on_*(): what the app does with events can't change while the app runs",
            );
        }

        &self.events
    }

    /// Keys that go down and up, in any window, and whether something has focus there or not. Return whether the key is
    /// taken: then it is no shortcut of the menu bar either.
    ///
    /// From a popover a key goes on to what is around the view that opened it before it comes here. While a menu is open it
    /// has the keys that it uses, and one that the app takes closes it. A window copies the text
    /// that is selected in it before the app hears of the key, and moves focus with Tab only if the app did not take that.
    ///
    /// ```no_run
    /// # use elg_app::{App, Key};
    /// # use elg_ui::KeyKind;
    /// let app = App::new();
    ///
    /// app.on_key(|event| {
    ///     let find = event.kind == KeyKind::Down
    ///         && event.key == Key::Letter('F')
    ///         && event.modifiers == elg_app::primary_modifier();
    ///
    ///     if find {
    ///         // Open the search.
    ///     }
    ///
    ///     find
    /// });
    /// ```
    pub fn on_key(&self, action: impl FnMut(&KeyEvent) -> bool + 'static) -> &Self {
        self.events_to_set()
            .add(action, |view, action| view.on_key(action));

        self
    }

    /// The same, heard before the views: a key that is taken here reaches none of them, nor what is typed with it if
    /// that is text. Only what is not for the content of a window does not come here, as the Escape that closes a menu.
    pub fn on_key_capture(&self, action: impl FnMut(&KeyEvent) -> bool + 'static) -> &Self {
        self.events_to_set()
            .add(action, |view, action| view.on_key_capture(action));

        self
    }

    /// The shortcuts of the app. They work in every window, and while a popover or a menu is open they are for what is
    /// around the view that opened it as well. A menu shows the keys of a command with [`MenuBarItem::command`](elg_ui::MenuBarItem::command).
    ///
    /// ```no_run
    /// # use elg_app::App;
    /// # use elg_ui::{KeyBinding, KeymapError, KeySequence, Keymap};
    /// # fn main() -> Result<(), KeymapError> {
    /// let app = App::new();
    /// let keymap = Keymap::new();
    ///
    /// keymap.set_defaults(vec![
    ///     KeyBinding::new("primary-s".parse::<KeySequence>()?, "save"),
    ///     KeyBinding::new("y y".parse::<KeySequence>()?, "copy-line")
    ///         .context("editor && normal".parse()?),
    /// ]);
    ///
    /// app.keymap(&keymap).on_commands(|command| {
    ///     let save = command == "save";
    ///
    ///     if save {
    ///         // Save what was not saved by a view.
    ///     }
    ///
    ///     save
    /// });
    /// # Ok(())
    /// # }
    /// ```
    pub fn keymap(&self, keymap: &Keymap) -> &Self {
        *self.events_to_set().0.keymap.borrow_mut() = Some(keymap.clone());
        self.menu_bar.set_keymap(keymap);

        self
    }

    /// Does the commands of the keymap that no view did ([`EventExt::on_commands`]). Return whether it was done: the key
    /// that asked for one that was not goes on to others.
    pub fn on_commands(&self, action: impl FnMut(&str) -> bool + 'static) -> &Self {
        self.events_to_set()
            .add(action, |view, action| view.on_commands(action));

        self
    }

    /// The pointer in any window, with locations from the top left corner of the window. Return whether the event is
    /// taken: a press that is taken has the rest of it, up to its release.
    pub fn on_pointer(&self, action: impl FnMut(&PointerEvent) -> bool + 'static) -> &Self {
        self.events_to_set()
            .add(pointer_in_window(action), |view, action| {
                view.on_pointer(action)
            });

        self
    }

    /// The same, heard before the views.
    pub fn on_pointer_capture(&self, action: impl FnMut(&PointerEvent) -> bool + 'static) -> &Self {
        self.events_to_set()
            .add(pointer_in_window(action), |view, action| {
                view.on_pointer_capture(action)
            });

        self
    }

    /// The wheel and touch pad scrolling in any window, with locations from the top left corner of the window.
    pub fn on_scroll(&self, action: impl FnMut(&ScrollEvent) -> bool + 'static) -> &Self {
        self.events_to_set()
            .add(scroll_in_window(action), |view, action| {
                view.on_scroll(action)
            });

        self
    }

    /// The same, heard before the views.
    pub fn on_scroll_capture(&self, action: impl FnMut(&ScrollEvent) -> bool + 'static) -> &Self {
        self.events_to_set()
            .add(scroll_in_window(action), |view, action| {
                view.on_scroll_capture(action)
            });

        self
    }

    /// Takes files or text dragged from outside the app onto any window when no inner view handles
    /// that kind of drop, with locations in window points from the top left corner of the window.
    ///
    /// Throws a usage error if the app is already running or if `options` takes neither files nor
    /// text. Use `eleganceui::desktop::read_file` to read dropped file paths across desktop and
    /// web.
    ///
    /// ```no_run
    /// # use elg_app::App;
    /// # use elg_ui::DropOptions;
    /// let app = App::new();
    ///
    /// app.on_drop(DropOptions::new().files(|files, at| {
    ///     let _ = (files, at);
    /// }));
    /// ```
    pub fn on_drop(&self, options: DropOptions) -> &Self {
        let events = self.events_to_set();

        if !options.accepts_files() && !options.accepts_text() {
            elg_core::throw_usage("App::on_drop: the options take neither files nor text");
        }

        events
            .0
            .around
            .borrow_mut()
            .push(Rc::new(move |view| view.on_drop(options.clone())));

        self
    }

    /// The same as [`on_drop`](Self::on_drop), configuring a fresh [`DropOptions`].
    ///
    /// ```no_run
    /// # use elg_app::App;
    /// let app = App::new();
    ///
    /// app.on_drop_with(|o| o.files(|files, at| {
    ///     let _ = (files, at);
    /// }));
    /// ```
    pub fn on_drop_with(&self, options: impl FnOnce(DropOptions) -> DropOptions) -> &Self {
        self.on_drop(options(DropOptions::default()))
    }
}

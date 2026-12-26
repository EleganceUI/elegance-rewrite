//! Drops from outside the app: files or text dragged over a window and let go on a view that takes
//! them.
//!
//! Specific views accept drops with [`DropExt::on_drop`] or [`DropExt::on_drop_with`] (written
//! `.on_drop(is_targeted: hovering, files: ...)` in `elg!`). To show a window-wide overlay while
//! external files are dragged anywhere over the window, read
//! [`WindowRef::is_dragging_files`](crate::WindowRef::is_dragging_files) from
//! [`WindowKey`](crate::WindowKey). To catch drops that no inner view handles across any window,
//! register a fallback with `App::on_drop` / `App::on_drop_with`.
//!
//! To read dropped files on both desktop and web, use `eleganceui::desktop::read_file`: on the web
//! the browser gives dropped bytes rather than a filesystem path, and `read_file` resolves the
//! synthetic paths delivered to drop handlers.

use crate::controls::control::IntoBinding;
use crate::environment::EnvironmentValues;
use crate::events::EventHandler;
use crate::events::callback;
use crate::events::event_element::{DisabledKey, handled};
use crate::events::target::HandlerRef;
use crate::view::{IntoView, View};
use elg_core::throw_usage;
use elg_geometry::Point;
use elg_reactive::{Binding, untrack};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// What takes the files of a drop and the place in the view where they were let go.
type TakeFiles = Rc<dyn Fn(&[PathBuf], Point)>;
/// What takes the text of a drop and the place.
type TakeText = Rc<dyn Fn(&str, Point)>;

/// What a view does with what is dropped on it. The locations are in the view's own coordinates.
#[derive(Clone, Default)]
pub struct DropOptions {
    files: Option<TakeFiles>,
    text: Option<TakeText>,
    targeted: Option<Rc<dyn Fn(bool)>>,
    is_targeted: Option<Binding<bool>>,
}

#[crate::dot_helpers]
impl DropOptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes files that are dropped on the view, with the drop position in the view's own
    /// coordinates. Use `eleganceui::desktop::read_file` to read dropped files on every platform:
    /// in a browser, which gives a dropped file's bytes rather than a filesystem path, each path
    /// refers to the in-memory copy kept by the page.
    pub fn files(mut self, action: impl FnMut(&[PathBuf], Point) + 'static) -> Self {
        let action = RefCell::new(action);

        self.files = Some(Rc::new(move |files, at| {
            if let Ok(mut action) = action.try_borrow_mut() {
                action(files, at);
            }
        }));

        self
    }

    /// Takes text that is dropped on the view, where the window system gives the text of a drop.
    pub fn text(mut self, action: impl FnMut(&str, Point) + 'static) -> Self {
        let action = RefCell::new(action);

        self.text = Some(Rc::new(move |text, at| {
            if let Ok(mut action) = action.try_borrow_mut() {
                action(text, at);
            }
        }));

        self
    }

    /// Hears whether the view is the one that a drop that goes on would land on: true as the drag
    /// comes over it, and false as it goes elsewhere, is let go of, or ends.
    pub fn targeted(mut self, action: impl FnMut(bool) + 'static) -> Self {
        self.targeted = Some(callback::action_of(action));

        self
    }

    /// Binding counterpart to [`targeted`](Self::targeted): automatically set to true while a
    /// matching drag hovers over this view and cleared to false on leave, cancel, or drop.
    ///
    /// In `elg!`, pass a `State<bool>` or `Binding<bool>` directly:
    /// `.on_drop(is_targeted: hovering, files: |paths, at| { ... })`.
    pub fn is_targeted(mut self, is_targeted: impl IntoBinding<bool>) -> Self {
        self.is_targeted = Some(is_targeted.into_binding());

        self
    }

    /// Whether these options handle dropped files.
    pub fn accepts_files(&self) -> bool {
        self.files.is_some()
    }

    /// Whether these options handle dropped text.
    pub fn accepts_text(&self) -> bool {
        self.text.is_some()
    }
}

/// What a view that takes drops does with them, as the dispatcher asks.
#[derive(Clone)]
pub struct DropBinding {
    pub(crate) files: Option<TakeFiles>,
    pub(crate) text: Option<TakeText>,
    pub(crate) targeted: Option<Rc<dyn Fn(bool)>>,
    pub(crate) is_targeted: Option<Binding<bool>>,
}

struct DropHandler {
    options: DropOptions,
    environment: EnvironmentValues,
}

impl EventHandler for DropHandler {
    fn drop_binding(&self) -> Option<DropBinding> {
        // A view that is disabled takes nothing, and what is around it may take the drop.
        if untrack(|| self.environment.get::<DisabledKey>()) {
            return None;
        }

        Some(DropBinding {
            files: self.options.files.clone(),
            text: self.options.text.clone(),
            targeted: self.options.targeted.clone(),
            is_targeted: self.options.is_targeted,
        })
    }

    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn update_from(&mut self, other: &dyn EventHandler) -> bool {
        let Some(other) = other
            .as_any_handler()
            .and_then(|other| other.downcast_ref::<Self>())
        else {
            return false;
        };

        self.options = other.options.clone();
        self.environment = other.environment.clone();

        true
    }
}

/// The modifier that makes a view take drops.
#[crate::dot_helpers]
pub trait DropExt: IntoView + Sized {
    /// Takes drops configured on [`DropOptions`]: written `.on_drop(is_targeted: hovering, files: ..)`
    /// in `elg!`.
    fn on_drop_with(self, options: impl FnOnce(DropOptions) -> DropOptions) -> View {
        self.on_drop(options(DropOptions::default()))
    }

    /// Takes what is dragged from outside the app and dropped on the view: the innermost view under
    /// the pointer that takes that kind of drop gets it, unless it is disabled. Throws a usage
    /// error when `options` takes neither files nor text.
    ///
    /// Use `eleganceui::desktop::read_file` to read dropped file paths across desktop and web.
    fn on_drop(self, options: DropOptions) -> View {
        if options.files.is_none() && options.text.is_none() {
            throw_usage("on_drop: the options take neither files nor text");
        }

        handled(self, move |context| {
            let handler: HandlerRef = Rc::new(RefCell::new(DropHandler {
                options: options.clone(),
                environment: context.environment().clone(),
            }));

            handler
        })
    }
}

impl<V: IntoView> DropExt for V {}

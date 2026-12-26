//! What views hear of the user: the events, and the handler that receives them for one element.

pub(crate) mod callback;
pub(crate) mod dispatcher;
pub(crate) mod drag_drop;
pub(crate) mod drop;
pub(crate) mod event_element;
pub(crate) mod focus;
pub(crate) mod focus_place;
pub(crate) mod focus_ring;
pub(crate) mod focus_scope;
pub(crate) mod gestures;
pub(crate) mod handlers;
pub(crate) mod target;

use elg_geometry::{Point, Rect};
use elg_platform::{GesturePhase, Key, Modifiers, PointerButton, PointerSource};

/// How long the pointer must rest on a view before it counts as hovered, and how long after it left
/// before it stops counting, in seconds. Moving across a view faster than `enter` does not hover it,
/// and coming back within `exit` takes the leave back. Both are 0 where nothing sets them.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HoverDelay {
    pub enter: f64,
    pub exit: f64,
}

#[crate::dot_helpers]
impl HoverDelay {
    /// Seconds the pointer rests before hovering starts.
    pub fn enter(mut self, seconds: f64) -> Self {
        self.enter = seconds;

        self
    }

    /// Seconds it lingers before hovering ends.
    pub fn exit(mut self, seconds: f64) -> Self {
        self.exit = seconds;

        self
    }
}

/// The shape of the mouse pointer over a view. The innermost view under it with a style other than
/// `Automatic` decides; with none, it is the arrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PointerStyle {
    /// No style of its own: the views around it decide.
    #[default]
    Automatic,
    Arrow,
    /// A hand, over what can be clicked.
    Pointer,
    /// The I-beam, over text to select or edit.
    Text,
    Crosshair,
    Move,
    /// Busy: nothing can be done until it is over.
    Wait,
    /// Busy, but input still works.
    Progress,
    ResizeHorizontal,
    ResizeVertical,
    /// The corners from the top left to the bottom right.
    ResizeNwse,
    /// The corners from the top right to the bottom left.
    ResizeNesw,
    NotAllowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerKind {
    Down,
    Up,
    /// Only sent to the handler that captured the pointer.
    Move,
    /// The press is over without a release: whatever it began is given up.
    Cancel,
    /// The pointer moved over the view while nothing had it captured.
    Hover,
}

/// A pointer event. `location` is in the window's coordinates for an [`EventHandler`], and in the
/// view's own for the handlers that views are given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerEvent {
    pub kind: PointerKind,
    pub location: Point,
    /// The button that went down or up.
    pub button: PointerButton,
    /// 2 for the second click of a double click, and so on.
    pub click_count: u32,
    pub modifiers: Modifiers,
    /// Always in the window's coordinates.
    pub window_location: Point,
    /// What kind of pointing device produced this event.
    pub source: PointerSource,
}

impl Default for PointerEvent {
    /// A move to the top left corner, of the left button, for a single click.
    fn default() -> Self {
        Self::new(PointerKind::Move, Point::default())
    }
}

impl PointerEvent {
    /// An event at `location` of the left button, for a single click.
    pub fn new(kind: PointerKind, location: Point) -> Self {
        Self {
            kind,
            location,
            button: PointerButton::Left,
            click_count: 1,
            modifiers: Modifiers::default(),
            window_location: location,
            source: PointerSource::Mouse,
        }
    }
}

/// A scroll of the wheel or a touch pad. The distances are in points, positive toward the end of
/// the content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollEvent {
    pub location: Point,
    pub window_location: Point,
    pub dx: f32,
    pub dy: f32,
    /// Fine distances, as a touch pad gives, and not those of the notches of a wheel.
    pub precise: bool,
    pub modifiers: Modifiers,
    pub phase: GesturePhase,
    /// The coasting that follows a touch pad gesture.
    pub momentum: bool,
    /// When it happened, on the clock of [`elg_core::seconds_now`]; 0 if unknown.
    pub time: f64,
}

impl ScrollEvent {
    pub fn new(location: Point, dx: f32, dy: f32) -> Self {
        Self {
            location,
            window_location: location,
            dx,
            dy,
            precise: false,
            modifiers: Modifiers::default(),
            phase: GesturePhase::None,
            momentum: false,
            time: 0.0,
        }
    }
}

/// A pinch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MagnifyEvent {
    pub location: Point,
    /// Since the gesture began: 2 is twice as big.
    pub scale: f32,
    /// Since the last event, as a factor.
    pub delta: f32,
    pub phase: GesturePhase,
}

/// A twist of two fingers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotateEvent {
    pub location: Point,
    /// Since the gesture began, clockwise.
    pub degrees: f32,
    /// Since the last event.
    pub delta: f32,
    pub phase: GesturePhase,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TextInputEvent {
    /// Text to insert.
    Commit(String),
    /// The input method's text in progress, which replaces the previous one; empty ends it. The
    /// cursor is in bytes into the text.
    Composition { text: String, cursor: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyEvent {
    pub kind: KeyKind,
    pub key: Key,
    pub modifiers: Modifiers,
    /// The system repeats the key that is held.
    pub repeat: bool,
}

impl KeyEvent {
    pub fn new(kind: KeyKind, key: Key) -> Self {
        Self {
            kind,
            key,
            modifiers: Modifiers::default(),
            repeat: false,
        }
    }
}

/// A press and release of one button inside a view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClickEvent {
    /// Where it was released, from the top left corner of the view.
    pub location: Point,
    pub window_location: Point,
    pub button: PointerButton,
    pub modifiers: Modifiers,
    pub click_count: u32,
}

impl Default for ClickEvent {
    /// A single click of the left button at the top left corner.
    fn default() -> Self {
        Self {
            location: Point::default(),
            window_location: Point::default(),
            button: PointerButton::Left,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
    }
}

/// Which clicks a click handler takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClickOptions {
    pub button: PointerButton,
    /// 2 takes double clicks, and lets the first click go on to the handlers outside; 3 takes
    /// triple clicks, and so on.
    pub count: u32,
}

#[crate::dot_helpers]
impl ClickOptions {
    pub fn button(mut self, button: PointerButton) -> Self {
        self.button = button;

        self
    }

    pub fn count(mut self, count: u32) -> Self {
        self.count = count;

        self
    }
}

impl Default for ClickOptions {
    fn default() -> Self {
        Self {
            button: PointerButton::Left,
            count: 1,
        }
    }
}

/// What a handler did with an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EventResult {
    /// The event goes no further. Consuming a `Down` captures the pointer: the handler then
    /// receives the moves and the `Up` wherever the pointer goes.
    pub consumed: bool,
    /// What the handler shows changed, so a frame is needed.
    pub redraw: bool,
    /// With `consumed` on a `Down`: gestures around the view may take the press over, and the
    /// handler then gets `Cancel`. For presses that are clicks; handlers that follow the pointer
    /// themselves, like a slider, leave it off.
    pub cancellable: bool,
}

impl EventResult {
    pub const NONE: Self = Self {
        consumed: false,
        redraw: false,
        cancellable: false,
    };

    pub fn consumed() -> Self {
        Self {
            consumed: true,
            ..Self::NONE
        }
    }

    pub fn consumed_if(consumed: bool) -> Self {
        Self {
            consumed,
            ..Self::NONE
        }
    }
}

/// Which handlers of a route hear an event first: those of the `Capture` phase, from the outermost
/// element in, then those of the `Bubble` phase, from the innermost element out. The first to
/// consume the event ends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EventPhase {
    Capture,
    #[default]
    Bubble,
}

/// What an element does for keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FocusRole {
    /// It is a stop of its own when its handler says it is focusable.
    #[default]
    Plain,
    /// A view that tracks whether focus is inside it: a stop of its own only when nothing inside
    /// it is focusable.
    Scope,
    /// The view and everything inside it are out of keyboard focus.
    Blocks,
    /// A press on the view or inside it leaves focus where it is, though Tab comes to what is in it: for what is about the
    /// view with focus, such as a menu bar.
    KeepsOnPress,
}

/// How a gesture competes with others for a press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GesturePriority {
    /// The innermost gesture that recognizes the press takes it.
    #[default]
    Normal,
    /// Offered the press before the gestures inside its view, and may take it from controls that
    /// keep their presses.
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GestureOptions {
    pub priority: GesturePriority,
    /// Recognizes alongside whatever has the press, without taking it, and is not cancelled when
    /// the others recognize.
    pub simultaneous: bool,
}

#[crate::dot_helpers]
impl GestureOptions {
    pub fn priority(mut self, priority: impl Into<GesturePriority>) -> Self {
        let priority = priority.into();

        self.priority = priority;

        self
    }

    pub fn simultaneous(mut self, simultaneous: bool) -> Self {
        self.simultaneous = simultaneous;

        self
    }
}

/// A pointer gesture: it watches presses on its view without taking them, until it recognizes one
/// and takes it over. From then on the press's events come to the pointer method of its handler.
pub trait GestureRecognizer {
    /// The press's down, moves and up, in the coordinates of the window with the frame of the
    /// view. True takes the press over.
    fn observe(&mut self, event: &PointerEvent, frame: Rect) -> bool;

    /// When it wants [`expire`](Self::expire), on the clock of [`elg_core::seconds_now`].
    fn deadline(&self) -> Option<f64> {
        None
    }

    /// The deadline passed. True takes the press over.
    fn expire(&mut self) -> bool {
        false
    }

    /// The press ended without this taking it, or something else took it.
    fn reset(&mut self);

    fn options(&self) -> GestureOptions;
}

/// Receives the events of one mounted view. Every method ignores the event by default.
pub trait EventHandler {
    /// A pointer event over the view, or for the view that captured the pointer. `location` is in
    /// the window's coordinates, `frame` is where the view is.
    fn pointer(&mut self, _event: &PointerEvent, _frame: Rect) -> EventResult {
        EventResult::NONE
    }

    /// The pointer entered or left the view, after the hover delay.
    fn hover(&mut self, _inside: bool) -> EventResult {
        EventResult::NONE
    }

    fn pointer_style(&self, _location: Point) -> PointerStyle {
        PointerStyle::Automatic
    }

    fn scroll(&mut self, _event: &ScrollEvent, _frame: Rect) -> EventResult {
        EventResult::NONE
    }

    fn magnify(&mut self, _event: &MagnifyEvent) -> EventResult {
        EventResult::NONE
    }

    fn rotate(&mut self, _event: &RotateEvent) -> EventResult {
        EventResult::NONE
    }

    fn two_finger_double_tap(&mut self, _location: Point) -> EventResult {
        EventResult::NONE
    }

    fn key(&mut self, _event: &KeyEvent) -> EventResult {
        EventResult::NONE
    }

    /// Does a command, which is what a shortcut of the keymap asks for.
    fn command(&mut self, _command: &str) -> EventResult {
        EventResult::NONE
    }

    /// The words that contexts of the keymap know the view by.
    fn key_context(&self) -> Option<String> {
        None
    }

    /// Whether shortcuts with no modifiers work in the view though text is typed there, if the view says.
    fn plain_shortcuts(&self) -> Option<bool> {
        None
    }

    /// Whether the view takes keyboard focus, by Tab and by clicks.
    fn focusable(&self) -> bool {
        false
    }

    /// The phase in which it hears the events that have two.
    fn phase(&self) -> EventPhase {
        EventPhase::Bubble
    }

    fn focus_role(&self) -> FocusRole {
        FocusRole::Plain
    }

    /// The view gained or lost keyboard focus.
    fn focus(&mut self, _focused: bool) -> EventResult {
        EventResult::NONE
    }

    /// Whether the focused view takes text input.
    fn accepts_text_input(&self) -> bool {
        false
    }

    fn text_input(&mut self, _event: &TextInputEvent) -> EventResult {
        EventResult::NONE
    }

    /// Whether the text input of the platform is for a secret: no learning of what is typed, and no
    /// input method.
    fn secure_text_input(&self) -> bool {
        false
    }

    /// Where the text is put, as a rectangle in the window and where the caret is across it, for
    /// the input method to show what it has next to it.
    fn text_input_area(&self) -> Option<(Rect, f32)> {
        None
    }

    /// The delay of this handler alone; `None` uses the environment's.
    fn hover_delay(&self) -> Option<HoverDelay> {
        None
    }

    /// Whether the view is hit anywhere in its frame, and not only where its content is.
    fn covers_frame(&self) -> bool {
        false
    }

    /// Whether pressing on the view moves the window.
    fn drags_window(&self) -> bool {
        false
    }

    /// What the view does with a drop, if it takes any.
    fn drop_binding(&self) -> Option<crate::events::drop::DropBinding> {
        None
    }

    /// Takes the start payload of an in-app drag source that just activated.
    #[doc(hidden)]
    fn take_drag_start(&mut self) -> Option<crate::events::drag_drop::DragStart> {
        None
    }

    /// What the view does as an in-app drop destination, if it is one.
    #[doc(hidden)]
    fn drop_destination_binding(&self) -> Option<crate::events::drag_drop::DropDestinationBinding> {
        None
    }

    /// The gesture recognizer this is, if it is one.
    fn recognizer(&mut self) -> Option<&mut dyn GestureRecognizer> {
        None
    }

    /// Exposes this handler for in-place configuration updates when its view is reconciled.
    #[doc(hidden)]
    fn as_any_handler(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// Updates this handler's callbacks and options from a freshly built handler of the same type
    /// while preserving in-flight press, hover, or gesture state.
    #[doc(hidden)]
    fn update_from(&mut self, _other: &dyn EventHandler) -> bool {
        false
    }
}

/// Whether `point` is in `rect`, which holds its top and left edges and not the bottom and right.
pub(crate) fn contains(rect: Rect, point: Point) -> bool {
    point.x >= rect.x && point.y >= rect.y && point.x < rect.max_x() && point.y < rect.max_y()
}

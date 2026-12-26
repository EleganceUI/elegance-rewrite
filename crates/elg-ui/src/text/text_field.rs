//! The text field and the text area: a line of text, or several, that the person using the app edits.
//! A style draws the box around the text; the text and the editing are the field's own.

use crate::controls::control::IntoBinding;
use crate::controls::separator::Separator;
use crate::environment::EnvironmentValues;
use crate::environment::clipboard::ClipboardKey;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Prop};
use crate::environment::system::{DynamicTypeScaleKey, LayoutDirectionKey, sanitize_text_scale};
use crate::events::callback;
use crate::events::event_element::DisabledKey;
use crate::events::focus::{FocusKey, FocusManager};
use crate::events::gestures::{AxisDragTracker, AxisDragUpdate, DragAxis};
use crate::events::handlers::EventExt;
use crate::events::target::{EventBinding, HandlerRef};
use crate::events::{
    EventHandler, EventResult, HoverDelay, KeyEvent, KeyKind, PointerEvent, PointerKind,
    PointerStyle, ScrollEvent, TextInputEvent, contains,
};
use crate::floating::floating_view::{FloatingKind, floating_view};
use crate::floating::opened_at::OpenedAt;
use crate::floating::{FloatingBoundary, FloatingOptions};
use crate::graphics::decoration::{DecorationExt, ringed};
use crate::graphics::effects::EffectsExt;
use crate::graphics::paint::DisplayList;
use crate::graphics::shapes::Shape;
use crate::layout::Layout;
use crate::layout::modifiers::ViewExt;
use crate::menus::menu::{Menu, MenuItem, menu_motion};
use crate::menus::menu_bar::{MenuRole, shortcut_text, standard_shortcut};
use crate::styles::theme::{ForegroundKey, ThemeColor, TintKey};
use crate::text::editor::{InputFilter, wrap_input_filter};
use crate::text::field_state::{FieldColors, FieldMetrics, FieldState, Shared, Styler};
use crate::text::font::{FontKey, FontsKey};
use crate::text::run_style::TextSpan;
use crate::text::selection::selection_color;
use crate::text::wipe::wipe;
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::update::ViewSlot;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::throw_usage;
use elg_geometry::{EdgeInsets, Point, ProposedSize, Rect, Size};
use elg_paint::ShapeStyle;
use elg_platform::{Key, PointerButton, PointerSource};
use elg_reactive::{Binding, State, untrack};
use std::cell::RefCell;
use std::rc::Rc;

pub use crate::text::editor::{TextEdit, TextSelection};

/// What sees the keys before the field does.
type KeyFilter = Rc<dyn Fn(&KeyEvent) -> bool>;

/// What a [`TextFieldStyle`] draws a field from: the text, and the state of the field. The reads are
/// tracked, so use them in reactive arguments; the body of a style is made once.
#[derive(Clone)]
pub struct TextFieldConfiguration {
    field: View,
    focused: State<bool>,
    hovered: State<bool>,
    enabled: Rc<dyn Fn() -> bool>,
    read_only: State<bool>,
}

impl TextFieldConfiguration {
    /// The editable text, which takes the font and the colours of where the style puts it.
    pub fn field(&self) -> View {
        self.field.clone()
    }

    /// Has keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.focused.get()
    }

    /// The pointer is over it.
    pub fn is_hovered(&self) -> bool {
        self.hovered.get()
    }

    /// False inside `.disabled(true)`.
    pub fn is_enabled(&self) -> bool {
        (self.enabled)()
    }

    /// True while `.read_only(true)` prevents edits.
    pub fn is_read_only(&self) -> bool {
        self.read_only.get()
    }
}

/// How a text field looks around its text. The field handles the pointer, keys and focus itself; the
/// style draws what is around the text, and its focus.
pub trait TextFieldStyle: 'static {
    /// The appearance of a field, made once for it, where the environment of the field is current.
    fn make_body(&self, field: TextFieldConfiguration) -> View;
}

crate::environment::define_style_key! {
    any = AnyTextFieldStyle,
    key = TextFieldStyleKey,
    trait = TextFieldStyle,
    name = "elg.text_field_style",
    default = RoundedBorderTextFieldStyle,
    any_doc = "A style of text fields as the environment holds it.",
    key_doc = "The style of the text fields below, which is read when a field is made.",
}

/// The style of the text fields inside a view.
#[crate::dot_helpers]
pub trait TextFieldExt: IntoView + Sized {
    fn text_field_style(self, style: impl TextFieldStyle) -> View {
        self.environment::<TextFieldStyleKey>(AnyTextFieldStyle::new(style))
    }
}

impl<V: IntoView> TextFieldExt for V {}

/// A line of text, or a few, that is edited. The text is a binding that every edit writes, and that
/// the field follows when it is changed somewhere else. It takes the width it is offered, and edits
/// with the keys of the system: moving by characters and words, selecting with Shift, a double press
/// for a word and a triple press for all of it, copying, cutting and pasting, and undoing; text an
/// input method composes is shown underlined until it is committed.
///
/// Enter submits. With a line limit above 1 the field wraps and grows by a line up to it, and then
/// scrolls; Shift with Enter starts a new line. A secure field shows a bullet for each character, gives
/// nothing to the clipboard, keeps no history, and overwrites what it replaces; it is one line.
pub struct TextField {
    placeholder: Prop<String>,
    text: Binding<String>,
    selection: Option<Binding<TextSelection>>,
    secure: Prop<bool>,
    read_only: Prop<bool>,
    line_limit: Prop<usize>,
    max_length: Option<Prop<usize>>,
    on_submit: Option<Rc<dyn Fn()>>,
    on_key: Option<KeyFilter>,
    on_input_filter: Option<InputFilter>,
    styler: Option<Styler>,
    area: bool,
}

#[crate::dot_helpers]
impl TextField {
    /// A field that shows `placeholder` while it is empty.
    pub fn new(placeholder: impl IntoProp<String>, text: impl IntoBinding<String>) -> Self {
        Self {
            placeholder: placeholder.into_prop(),
            text: text.into_binding(),
            selection: None,
            secure: Prop::Value(false),
            read_only: Prop::Value(false),
            line_limit: Prop::Value(1),
            max_length: None,
            on_submit: None,
            on_key: None,
            on_input_filter: None,
            styler: None,
            area: false,
        }
    }

    /// Runs `action` on Enter.
    pub fn on_submit(mut self, action: impl FnMut() + 'static) -> Self {
        self.on_submit = Some(callback::action(action));

        self
    }

    /// A secret, as a password is. The field is one line, and throws a usage error if it is given a
    /// line limit.
    pub fn secure(mut self, secure: impl IntoProp<bool>) -> Self {
        self.secure = secure.into_prop();

        self
    }

    /// Prevents editing while keeping the field focusable, selectable, and copyable.
    pub fn read_only(mut self, read_only: impl IntoProp<bool>) -> Self {
        self.read_only = read_only.into_prop();

        self
    }

    /// Binds the caret and selection range (UTF-8 byte offsets) so code can read and control them.
    pub fn selection(mut self, selection: impl IntoBinding<TextSelection>) -> Self {
        self.selection = Some(selection.into_binding());

        self
    }

    /// More than 1: the field wraps and grows up to this many lines, and then scrolls.
    pub fn line_limit(mut self, lines: impl IntoProp<usize>) -> Self {
        self.line_limit = lines.into_prop();

        self
    }

    /// Limits inserted text so the field holds at most `max_length` Unicode characters.
    pub fn max_length(mut self, max_length: impl IntoProp<usize>) -> Self {
        self.max_length = Some(max_length.into_prop());

        self
    }

    /// Validates or transforms inserted text before committing it to the buffer (typing, paste,
    /// and IME commits). Return `Some(text)` to accept (optionally transformed) or `None` to reject.
    pub fn on_input_filter(
        mut self,
        filter: impl FnMut(&TextEdit<'_>) -> Option<String> + 'static,
    ) -> Self {
        self.on_input_filter = Some(wrap_input_filter(filter));

        self
    }

    /// Styles the text: `styler` is given the text each time it changes, and says which stretches of
    /// it have a font, a colour, a background or lines of their own. Ranges that are outside the
    /// text, empty, or overlap an earlier one are left out, and ones that end inside a character end
    /// before it. It is app code: what it throws leaves the text unstyled. A secure field is never
    /// styled.
    pub fn styler(mut self, styler: impl Fn(&str) -> Vec<TextSpan> + 'static) -> Self {
        self.styler = Some(Rc::new(styler));

        self
    }

    /// Sees the keys before the field does; one that it takes the field does not see, as for the
    /// arrows of a list of what the text completes to.
    pub fn on_key(mut self, action: impl FnMut(&KeyEvent) -> bool + 'static) -> Self {
        self.on_key = Some(callback::filter(action));

        self
    }
}

/// Several lines of text that are edited, for notes and messages: it edits like a [`TextField`], takes
/// the height it is offered, and scrolls through longer text. Enter starts a new line, and the primary
/// modifier with Enter submits.
pub struct TextArea {
    field: TextField,
}

#[crate::dot_helpers]
impl TextArea {
    pub fn new(placeholder: impl IntoProp<String>, text: impl IntoBinding<String>) -> Self {
        let mut field = TextField::new(placeholder, text);

        field.area = true;

        Self { field }
    }

    pub fn on_submit(mut self, action: impl FnMut() + 'static) -> Self {
        self.field = self.field.on_submit(action);

        self
    }

    /// Prevents editing while keeping the area focusable, selectable, and copyable.
    pub fn read_only(mut self, read_only: impl IntoProp<bool>) -> Self {
        self.field = self.field.read_only(read_only);

        self
    }

    /// Binds the caret and selection range (UTF-8 byte offsets) so code can read and control them.
    pub fn selection(mut self, selection: impl IntoBinding<TextSelection>) -> Self {
        self.field = self.field.selection(selection);

        self
    }

    /// Limits inserted text so the area holds at most `max_length` Unicode characters.
    pub fn max_length(mut self, max_length: impl IntoProp<usize>) -> Self {
        self.field = self.field.max_length(max_length);

        self
    }

    /// Validates or transforms inserted text before committing it to the buffer (typing, paste,
    /// and IME commits). Return `Some(text)` to accept (optionally transformed) or `None` to reject.
    pub fn on_input_filter(
        mut self,
        filter: impl FnMut(&TextEdit<'_>) -> Option<String> + 'static,
    ) -> Self {
        self.field = self.field.on_input_filter(filter);

        self
    }

    pub fn on_key(mut self, action: impl FnMut(&KeyEvent) -> bool + 'static) -> Self {
        self.field = self.field.on_key(action);

        self
    }

    /// As [`TextField::styler`].
    pub fn styler(mut self, styler: impl Fn(&str) -> Vec<TextSpan> + 'static) -> Self {
        self.field = self.field.styler(styler);

        self
    }
}

impl IntoView for TextArea {
    fn into_view(self) -> View {
        self.field.into_view()
    }
}

impl IntoView for TextField {
    fn into_view(self) -> View {
        // A secret is one line.
        if let (Some(true), Some(lines)) =
            (self.secure.static_value(), self.line_limit.static_value())
            && *lines > 1
        {
            throw_usage("TextField: a secure field is one line (line_limit must be 1)");
        }

        View::new(self)
    }
}

/// Mutable callbacks and environment shared by a mounted field and its event handler so
/// [`TextField::update`] can refresh them without replacing the field or losing editing state.
struct FieldRuntime {
    environment: RefCell<EnvironmentValues>,
    env_version: State<u64>,
    read_only: State<bool>,
    on_submit: RefCell<Option<Rc<dyn Fn()>>>,
    on_key: RefCell<Option<KeyFilter>>,
}

/// State of the field's built-in context menu (Cut / Copy / Paste / Select All).
struct BuiltinMenu {
    open: State<bool>,
    reopen: State<u32>,
    at: Rc<RefCell<Option<OpenedAt>>>,
    anchor: Rc<RefCell<Option<ElementId>>>,
}

impl BuiltinMenu {
    fn show_at(&self, at: OpenedAt) {
        *self.at.borrow_mut() = Some(at);

        if self.open.peek() {
            self.reopen.set(self.reopen.peek().wrapping_add(1));
        }

        self.open.set(true);
    }
}

impl ViewNode for TextField {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let environment = context.environment().clone();
        let clipboard = untrack(|| environment.get::<ClipboardKey>());
        let focus = untrack(|| environment.get::<FocusKey>());
        let mut state = FieldState::new(self.area, self.text, clipboard);

        state.selection_binding = self.selection;
        state.focus = focus;
        state.tree = Some(context.tree().downgrade());
        state.fonts = untrack(|| environment.get::<FontsKey>());
        state.styler = self.styler.clone();
        state.editor.set_input_filter(self.on_input_filter.clone());

        let state: Shared = Rc::new(RefCell::new(state));
        let (focused, hovered, read_only) =
            (State::new(false), State::new(false), State::new(false));
        let runtime = Rc::new(FieldRuntime {
            environment: RefCell::new(environment.clone()),
            env_version: State::new(0),
            read_only,
            on_submit: RefCell::new(self.on_submit.clone()),
            on_key: RefCell::new(self.on_key.clone()),
        });
        let enabled: Rc<dyn Fn() -> bool> = {
            let runtime = runtime.clone();

            Rc::new(move || {
                runtime.env_version.get();

                let environment = runtime.environment.borrow().clone();

                !environment.get::<DisabledKey>()
            })
        };
        let editor_slot = ViewSlot::new(self.editor_view(&state, read_only));
        let configuration = TextFieldConfiguration {
            field: editor_slot.view(),
            focused,
            hovered,
            enabled,
            read_only,
        };
        let style = untrack(|| environment.get::<TextFieldStyleKey>());
        let body = style.0.make_body(configuration);
        let menu = Rc::new(BuiltinMenu {
            open: State::new(false),
            reopen: State::new(0_u32),
            at: Rc::default(),
            anchor: Rc::default(),
        });
        let menu_state = state.clone();
        let body = floating_view(
            body,
            menu.open.binding(),
            Rc::new(move |_| builtin_context_menu(menu_state.clone())),
            FloatingOptions {
                boundary: FloatingBoundary::Screen,
                ..FloatingOptions::default()
            },
            FloatingKind {
                menu: true,
                at: Some(menu.at.clone()),
                reopen: Some(menu.reopen),
                style_motion: Some(menu_motion),
                ..FloatingKind::default()
            },
        );

        let access_state = state.clone();
        let handler: HandlerRef = Rc::new(RefCell::new(FieldHandler {
            state: state.clone(),
            runtime: runtime.clone(),
            menu: menu.clone(),
            focused,
            hovered,
            touch: AxisDragTracker::default(),
            touch_scrolling: false,
            touch_last_y: 0.0,
        }));
        let id = context.tree().insert(FieldElement {
            state: access_state,
            runtime,
            editor_slot,
            binding: EventBinding {
                handler,
                enabled: true,
                filtered: true,
                environment,
            },
        });

        state.borrow_mut().field_id = Some(id);

        context.bind_as(
            id,
            "enabled",
            Prop::from_environment(|environment| !environment.get::<DisabledKey>()),
            |element: &mut FieldElement, enabled| {
                element.binding.enabled = enabled;

                Change::None
            },
        );

        let body_id = body.lower(&context.with_spacer_axis(None));

        *menu.anchor.borrow_mut() = Some(body_id);
        context.tree().attach(id, body_id);

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<TextField>()) else {
            return false;
        };

        if self.area != old.area {
            return false;
        }

        let environment = context.environment().clone();
        let mut parts: Option<(Shared, Rc<FieldRuntime>, ViewSlot)> = None;

        context.tree().update_kind::<FieldElement>(id, |element| {
            element.binding.environment = environment.clone();
            parts = Some((
                element.state.clone(),
                element.runtime.clone(),
                element.editor_slot.clone(),
            ));

            Change::None
        });

        let Some((state, runtime, editor_slot)) = parts else {
            return false;
        };

        *runtime.environment.borrow_mut() = environment.clone();
        *runtime.on_submit.borrow_mut() = self.on_submit.clone();
        *runtime.on_key.borrow_mut() = self.on_key.clone();
        runtime.env_version.set(runtime.env_version.peek() + 1);

        if !context.rebind::<FieldElement, bool>(
            id,
            "enabled",
            Prop::from_environment(|environment| !environment.get::<DisabledKey>()),
        ) {
            return false;
        }

        let (editor_id, restyle) = {
            let mut state = state.borrow_mut();
            let had_styler = state.styler.is_some();
            let added_selection = state.selection_binding.is_none() && self.selection.is_some();

            state.binding = self.text;
            state.selection_binding = self.selection;

            if added_selection {
                state.has_synced_selection = false;
            }

            state.clipboard = untrack(|| environment.get::<ClipboardKey>());
            state.focus = untrack(|| environment.get::<FocusKey>());
            state.fonts = untrack(|| environment.get::<FontsKey>());
            state.metrics = metrics_of(&environment);
            state.styler = self.styler.clone();
            state.editor.set_input_filter(self.on_input_filter.clone());

            let restyle = had_styler || state.styler.is_some();

            if restyle {
                state.invalidate_styles();
                state.refresh_geometry();
            }

            (state.editor_id, restyle)
        };

        if restyle && let Some(editor_id) = editor_id {
            context.tree().invalidate_layout(editor_id);
        }

        editor_slot.update(&self.editor_view(&state, runtime.read_only));

        true
    }
}

impl TextField {
    fn editor_view(&self, state: &Shared, read_only_state: State<bool>) -> View {
        View::new(Editor {
            state: state.clone(),
            placeholder: self.placeholder.clone(),
            text: self.text,
            selection: self.selection,
            secure: self.secure.clone(),
            read_only: self.read_only.clone(),
            read_only_state,
            line_limit: self.line_limit.clone(),
            max_length: self.max_length.clone(),
            area: self.area,
        })
    }
}

/// The element of a field: it is hit in all of its frame, and lays out and paints what the style made.
struct FieldElement {
    binding: EventBinding,
    /// What a screen reader is told of the field, and what it sets in it.
    state: Shared,
    runtime: Rc<FieldRuntime>,
    editor_slot: ViewSlot,
}

impl FieldElement {
    fn body(layout: &Layout<'_>, id: ElementId) -> Option<ElementId> {
        layout.children(id).first().copied()
    }
}

impl ElementKind for FieldElement {
    fn name(&self) -> &'static str {
        "TextField"
    }

    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        use crate::accessibility::AccessRole;

        let state = self.state.borrow();

        info.role = if state.editor.is_secure() {
            AccessRole::PasswordField
        } else if state.editor.is_area() {
            AccessRole::TextArea
        } else {
            AccessRole::TextField
        };
        // A secret is not told.
        info.value = if state.editor.is_secure() {
            String::new()
        } else {
            state.editor.text().to_owned()
        };
        info.placeholder = state.placeholder.clone();
        info.label = state.placeholder.clone();
        info.disabled = !state.enabled;
        info.read_only = state.editor.is_read_only();
        info.can_focus = state.enabled;
        info.can_set_value = state.enabled && !state.editor.is_read_only();
    }

    fn accessibility_action(
        &mut self,
        action: &crate::accessibility::AccessibilityAction,
    ) -> Option<Box<dyn FnOnce()>> {
        use crate::accessibility::AccessibilityActionKind;

        let allowed = {
            let state = self.state.borrow();

            state.enabled && !state.editor.is_read_only()
        };

        if action.kind != AccessibilityActionKind::SetValue || !allowed {
            return None;
        }

        let (state, text) = (self.state.clone(), action.text.clone());

        Some(Box::new(move || {
            let changed = state.borrow_mut().editor.replace_all(&text);

            if changed {
                sync_after_edit(&state, true);
            }
        }))
    }

    fn event_binding(&self) -> Option<EventBinding> {
        Some(self.binding.clone())
    }

    fn measure(&mut self, layout: &mut Layout<'_>, id: ElementId, proposal: ProposedSize) -> Size {
        Self::body(layout, id).map_or(Size::default(), |body| {
            layout.size_that_fits(body, proposal)
        })
    }

    fn arrange(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        bounds: Rect,
        proposal: ProposedSize,
    ) {
        if let Some(body) = Self::body(layout, id) {
            layout.place(body, Point::new(bounds.x, bounds.y), proposal);
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        if let Some(body) = Self::body(layout, id) {
            layout.paint(body, list);
        }
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        _: &mut Vec<ElementId>,
    ) -> bool {
        contains(layout.frame_of(id), point)
    }
}

/// The editable text, which a style places.
struct Editor {
    state: Shared,
    placeholder: Prop<String>,
    text: Binding<String>,
    selection: Option<Binding<TextSelection>>,
    secure: Prop<bool>,
    read_only: Prop<bool>,
    read_only_state: State<bool>,
    line_limit: Prop<usize>,
    max_length: Option<Prop<usize>>,
    area: bool,
}

fn max_length_prop(prop: &Option<Prop<usize>>) -> Prop<Option<usize>> {
    match prop {
        Some(prop) => match prop.static_value() {
            Some(&limit) => Prop::Value(Some(limit)),
            None => {
                let prop = prop.clone();

                Prop::from_environment(move |environment| Some(prop.get(environment)))
            }
        },
        None => Prop::Value(None),
    }
}

fn text_and_selection_prop(
    text: Binding<String>,
    selection: Option<Binding<TextSelection>>,
) -> Prop<(String, Option<TextSelection>)> {
    Prop::from_fn(move || (text.get(), selection.map(|binding| binding.get())))
}

impl ViewNode for Editor {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = context.tree().insert(EditorElement {
            state: self.state.clone(),
        });

        {
            let mut state = self.state.borrow_mut();

            state.editor_id = Some(id);
            state.metrics = metrics_of(context.environment());
        }

        let reveal_state = self.state.clone();

        context.tree().register_sync(
            id,
            Rc::new(move || {
                let (tree, editor_id, rect) = {
                    let mut state = reveal_state.borrow_mut();

                    if !std::mem::take(&mut state.pending_reveal) {
                        return;
                    }

                    (state.tree(), state.editor_id, state.caret_rect())
                };

                if let (Some(tree), Some(editor_id), Some(rect)) = (tree, editor_id, rect) {
                    tree.reveal_rect(editor_id, rect);
                }
            }),
        );

        context.bind_as(
            id,
            "font",
            Prop::from_environment(|environment| {
                let mut font = environment.get::<FontKey>();
                let scale = sanitize_text_scale(environment.get::<DynamicTypeScaleKey>());
                if (scale - 1.0).abs() > f32::EPSILON {
                    let scaled = font.size() * scale;
                    font = font.with_size(scaled);
                }

                font
            }),
            |element: &mut EditorElement, font| {
                let mut state = element.state.borrow_mut();

                if state.font == font {
                    return Change::None;
                }

                state.font = font;

                Change::Layout
            },
        );

        context.bind_as(
            id,
            "layout_direction",
            Prop::from_environment(|environment| environment.get::<LayoutDirectionKey>()),
            |element: &mut EditorElement, direction| {
                let mut state = element.state.borrow_mut();

                if state.layout_direction == direction {
                    return Change::None;
                }

                state.layout_direction = direction;

                Change::Layout
            },
        );

        context.bind_as(
            id,
            "colors",
            Prop::from_environment(colors_of),
            |element: &mut EditorElement, colors: FieldColors| {
                let mut state = element.state.borrow_mut();

                if state.colors == colors {
                    return Change::None;
                }

                state.colors = colors;

                Change::Paint
            },
        );

        context.bind_as(
            id,
            "enabled",
            Prop::from_environment(|environment| !environment.get::<DisabledKey>()),
            |element: &mut EditorElement, enabled| {
                element.state.borrow_mut().enabled = enabled;

                Change::Paint
            },
        );

        context.bind_as(
            id,
            "placeholder",
            self.placeholder.clone(),
            |element: &mut EditorElement, placeholder| {
                let mut state = element.state.borrow_mut();

                if state.placeholder == placeholder {
                    return Change::None;
                }

                state.placeholder = placeholder;

                Change::Layout
            },
        );

        let read_only_state = self.read_only_state;

        context.bind_as(
            id,
            "read_only",
            self.read_only.clone(),
            move |element: &mut EditorElement, read_only| {
                let changed = {
                    let mut state = element.state.borrow_mut();
                    let changed = state.editor.is_read_only() != read_only;

                    if changed {
                        state.editor.set_read_only(read_only);
                    }

                    changed
                };

                if read_only_state.peek() != read_only {
                    read_only_state.set(read_only);
                }

                if changed { Change::Paint } else { Change::None }
            },
        );

        context.bind_as(
            id,
            "max_length",
            max_length_prop(&self.max_length),
            |element: &mut EditorElement, max_length| {
                element.state.borrow_mut().editor.set_max_length(max_length);

                Change::None
            },
        );

        if !self.area {
            self.bind_kind(context, id);
        }

        // The text and selection follow their bindings, and a secret wipes the copy that it was given.
        context.bind_as(
            id,
            "text",
            text_and_selection_prop(self.text, self.selection),
            |element: &mut EditorElement,
             (value, requested_selection): (String, Option<TextSelection>)| {
                let (change, write_selection) = {
                    let mut state = element.state.borrow_mut();
                    let text_changed = state.editor.set_text(&value);

                    if state.editor.is_secure() {
                        wipe(value);
                    }

                    let mut sel_changed = false;
                    let mut write_selection: Option<(Binding<TextSelection>, TextSelection)> = None;

                    if let (Some(binding), Some(requested)) =
                        (state.selection_binding, requested_selection)
                    {
                        let explicitly_requested =
                            !state.has_synced_selection || requested != state.last_synced_selection;

                        if explicitly_requested {
                            let was_initialized = state.has_synced_selection;

                            sel_changed = state
                                .editor
                                .set_selection(requested.anchor, requested.caret);

                            let actual = state.editor.text_selection();

                            state.last_synced_selection = actual;
                            state.has_synced_selection = true;

                            if actual != requested {
                                write_selection = Some((binding, actual));
                            }

                            if was_initialized && sel_changed && state.focused {
                                state.pending_reveal = true;
                            }
                        } else if text_changed {
                            let actual = state.editor.text_selection();

                            state.last_synced_selection = actual;

                            if actual != requested {
                                write_selection = Some((binding, actual));
                            }
                        }
                    }

                    if text_changed || sel_changed {
                        state.restart_blink();
                        state.refresh_geometry();
                    }

                    let change = if text_changed || sel_changed {
                        Change::Layout
                    } else {
                        Change::None
                    };

                    (change, write_selection)
                };

                if let Some((binding, actual)) = write_selection {
                    binding.set(actual);
                }

                change
            },
        );

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Editor>()) else {
            return false;
        };

        if self.area != old.area || !Rc::ptr_eq(&self.state, &old.state) {
            return false;
        }

        self.state.borrow_mut().metrics = metrics_of(context.environment());

        let mut ok = context.rebind::<EditorElement, crate::text::font::Font>(
            id,
            "font",
            Prop::from_environment(|environment| {
                let mut font = environment.get::<FontKey>();
                let scale = sanitize_text_scale(environment.get::<DynamicTypeScaleKey>());
                if (scale - 1.0).abs() > f32::EPSILON {
                    let scaled = font.size() * scale;
                    font = font.with_size(scaled);
                }

                font
            }),
        );
        ok &= context.rebind::<EditorElement, elg_geometry::LayoutDirection>(
            id,
            "layout_direction",
            Prop::from_environment(|environment| environment.get::<LayoutDirectionKey>()),
        );
        ok &= context.rebind::<EditorElement, FieldColors>(
            id,
            "colors",
            Prop::from_environment(colors_of),
        );
        ok &= context.rebind::<EditorElement, bool>(
            id,
            "enabled",
            Prop::from_environment(|environment| !environment.get::<DisabledKey>()),
        );
        ok &= context.rebind::<EditorElement, String>(id, "placeholder", self.placeholder.clone());
        ok &= context.rebind::<EditorElement, bool>(id, "read_only", self.read_only.clone());
        ok &= context.rebind::<EditorElement, Option<usize>>(
            id,
            "max_length",
            max_length_prop(&self.max_length),
        );

        if !self.area {
            ok &= context.rebind::<EditorElement, bool>(id, "secure", self.secure.clone());
            ok &= context.rebind::<EditorElement, usize>(id, "line_limit", self.line_limit.clone());
        }

        ok &= context.rebind::<EditorElement, (String, Option<TextSelection>)>(
            id,
            "text",
            text_and_selection_prop(self.text, self.selection),
        );

        ok
    }
}

impl Editor {
    /// Whether it is a secret, and how many lines it can have, follow their props.
    fn bind_kind(&self, context: &LowerContext, id: ElementId) {
        context.bind_as(
            id,
            "secure",
            self.secure.clone(),
            |element: &mut EditorElement, secure| {
                let (dirty, binding, sel_update) = {
                    let mut state = element.state.borrow_mut();

                    if state.editor.is_secure() == secure {
                        return Change::None;
                    }

                    state.editor.set_secure(secure);
                    state.refresh_geometry();

                    let dirty = state
                        .editor
                        .take_dirty()
                        .then(|| state.editor.text().to_owned());
                    let sel_update = dirty
                        .is_some()
                        .then(|| take_selection_update(&mut state))
                        .flatten();

                    (dirty, state.binding, sel_update)
                };

                if let Some(text) = dirty {
                    binding.set(text);
                }

                if let Some((sel_binding, sel)) = sel_update {
                    sel_binding.set(sel);
                }

                Change::Layout
            },
        );

        context.bind_as(
            id,
            "line_limit",
            self.line_limit.clone(),
            |element: &mut EditorElement, lines| {
                let (dirty, binding, sel_update) = {
                    let mut state = element.state.borrow_mut();

                    state.editor.set_max_lines(lines);
                    state.refresh_geometry();

                    let dirty = state
                        .editor
                        .take_dirty()
                        .then(|| state.editor.text().to_owned());
                    let sel_update = dirty
                        .is_some()
                        .then(|| take_selection_update(&mut state))
                        .flatten();

                    (dirty, state.binding, sel_update)
                };

                if let Some(text) = dirty {
                    binding.set(text);
                }

                if let Some((sel_binding, sel)) = sel_update {
                    sel_binding.set(sel);
                }

                Change::Layout
            },
        );
    }
}

/// The sizes of the tokens that the text of a field is drawn with.
fn metrics_of(environment: &EnvironmentValues) -> FieldMetrics {
    FieldMetrics {
        caret_width: environment.token_length("classic.size.text_field.caret_width"),
        min_width: environment.token_length("classic.size.text_field.min_width"),
        underline: environment.token_length("classic.stroke.text_field.composition_underline"),
        underline_offset: environment
            .token_length("classic.offset.text_field.composition_underline"),
    }
}

/// The colours of the text of a field: tertiary for a placeholder and while disabled, and the tint for
/// the caret, with the selection of the tint.
fn colors_of(environment: &EnvironmentValues) -> FieldColors {
    FieldColors {
        text: environment.get::<ForegroundKey>(),
        placeholder: environment.color(ThemeColor::Tertiary),
        disabled_text: environment.color(ThemeColor::Tertiary),
        tint: environment.get::<TintKey>(),
        selection: selection_color(environment),
    }
}

/// The leaf that is the text of a field.
struct EditorElement {
    state: Shared,
}

impl ElementKind for EditorElement {
    fn name(&self) -> &'static str {
        "TextEditor"
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        self.state.borrow_mut().measure(proposal)
    }

    fn arrange(&mut self, layout: &mut Layout<'_>, id: ElementId, bounds: Rect, _: ProposedSize) {
        let mut state = self.state.borrow_mut();

        state.arranged(bounds);

        if state.pending_reveal {
            layout.request_sync(id);
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame = layout.frame_of(id);

        self.state.borrow_mut().paint(list, frame);
    }
}

/// Computes the selection binding write needed after an editor state change, if any.
fn take_selection_update(
    state: &mut FieldState,
) -> Option<(Binding<TextSelection>, TextSelection)> {
    let binding = state.selection_binding?;
    let current = state.editor.text_selection();

    if !state.has_synced_selection || state.last_synced_selection != current {
        state.last_synced_selection = current;
        state.has_synced_selection = true;

        Some((binding, current))
    } else {
        None
    }
}

/// Syncs text and selection bindings, refreshes layout, and optionally requests scroll-to-caret
/// after an edit or caret movement.
fn sync_after_edit(state: &Shared, reveal: bool) {
    let (text, text_binding, sel_update, tree, id) = {
        let mut state = state.borrow_mut();

        state.restart_blink();
        state.refresh_geometry();

        if reveal {
            state.pending_reveal = true;
        }

        let text = state
            .editor
            .take_dirty()
            .then(|| state.editor.text().to_owned());
        let sel_update = take_selection_update(&mut state);

        (
            text,
            state.binding,
            sel_update,
            state.tree(),
            state.editor_id,
        )
    };

    if let Some(text) = text {
        text_binding.set(text);
    }

    if let Some((sel_binding, sel)) = sel_update {
        sel_binding.set(sel);
    }

    if let (Some(tree), Some(id)) = (tree, id) {
        tree.invalidate_layout(id);
    }
}

/// Builds the default right-click / Menu-key context menu for a text field or area.
fn builtin_context_menu(state: Shared) -> View {
    let (secure, read_only, has_selection, has_text, has_clipboard) = {
        let state = state.borrow();
        let secure = state.editor.is_secure();
        let read_only = state.editor.is_read_only();
        let has_selection = state.editor.has_selection();
        let has_text = !state.editor.text().is_empty();
        let has_clipboard = if read_only {
            false
        } else {
            state.clipboard.text().is_some_and(|text| {
                let non_empty = !text.is_empty();

                if secure {
                    wipe(text);
                }

                non_empty
            })
        };

        (secure, read_only, has_selection, has_text, has_clipboard)
    };
    let shortcut_of = |role: MenuRole| {
        standard_shortcut(role)
            .map(|shortcut| shortcut_text(&shortcut))
            .unwrap_or_default()
    };

    let mut menu = Menu::new();
    let mut has_edit_items = false;

    if !secure && !read_only {
        let cut_state = state.clone();

        menu = menu.child(
            MenuItem::new("Cut", move || {
                let changed = {
                    let mut state = cut_state.borrow_mut();
                    let clipboard = state.clipboard.clone();

                    state.editor.cut(&clipboard)
                };

                if changed {
                    sync_after_edit(&cut_state, true);
                }
            })
            .shortcut(shortcut_of(MenuRole::Cut))
            .into_view()
            .disabled(!has_selection),
        );
        has_edit_items = true;
    }

    if !secure {
        let copy_state = state.clone();

        menu = menu.child(
            MenuItem::new("Copy", move || {
                let state = copy_state.borrow();
                let clipboard = state.clipboard.clone();

                state.editor.copy(&clipboard);
            })
            .shortcut(shortcut_of(MenuRole::Copy))
            .into_view()
            .disabled(!has_selection),
        );
        has_edit_items = true;
    }

    if !read_only {
        let paste_state = state.clone();

        menu = menu.child(
            MenuItem::new("Paste", move || {
                let changed = {
                    let mut state = paste_state.borrow_mut();
                    let clipboard = state.clipboard.clone();

                    state.editor.paste(&clipboard)
                };

                if changed {
                    sync_after_edit(&paste_state, true);
                }
            })
            .shortcut(shortcut_of(MenuRole::Paste))
            .into_view()
            .disabled(!has_clipboard),
        );
        has_edit_items = true;
    }

    if has_edit_items {
        menu = menu.child(Separator::horizontal());
    }

    let select_state = state;

    menu = menu.child(
        MenuItem::new("Select All", move || {
            select_state.borrow_mut().editor.select_all();
            sync_after_edit(&select_state, false);
        })
        .shortcut(shortcut_of(MenuRole::SelectAll))
        .into_view()
        .disabled(!has_text),
    );

    menu.into_view()
}

/// What the pointer and the keys do to a field.
struct FieldHandler {
    state: Shared,
    runtime: Rc<FieldRuntime>,
    menu: Rc<BuiltinMenu>,
    focused: State<bool>,
    hovered: State<bool>,
    touch: AxisDragTracker,
    touch_scrolling: bool,
    touch_last_y: f32,
}

impl FieldHandler {
    fn enabled(&self) -> bool {
        let environment = self.runtime.environment.borrow().clone();

        untrack(|| !environment.get::<DisabledKey>())
    }

    /// True if a user-supplied `.context_menu(...)` wraps this field, in which case the built-in
    /// menu yields so right-clicks and Menu/Shift+F10 bubble to it.
    fn has_outer_context_menu(&self) -> bool {
        let (tree, field_id) = {
            let state = self.state.borrow();

            (state.tree(), state.field_id)
        };
        let (Some(tree), Some(field_id)) = (tree, field_id) else {
            return false;
        };
        let mut above = tree.parent(field_id);

        while let Some(ancestor) = above {
            if tree
                .event_target(ancestor)
                .is_some_and(|target| target.is_context_menu())
            {
                return true;
            }

            above = tree.parent(ancestor);
        }

        false
    }

    fn context_menu_pointer(&self, event: &PointerEvent) -> EventResult {
        if self.has_outer_context_menu() {
            return EventResult::NONE;
        }

        if event.kind == PointerKind::Up {
            let tree = self.state.borrow().tree();
            let anchor = *self.menu.anchor.borrow();

            if let (Some(tree), Some(anchor)) = (tree, anchor)
                && let Some(at) = OpenedAt::pointer(&tree, anchor, event.location)
            {
                self.menu.show_at(at);
            }
        }

        EventResult {
            consumed: true,
            cancellable: true,
            ..EventResult::NONE
        }
    }

    fn open_context_menu_below(&self) {
        let tree = self.state.borrow().tree();
        let anchor = *self.menu.anchor.borrow();

        if let (Some(tree), Some(anchor)) = (tree, anchor)
            && let Some(frame) = tree.frame(anchor)
        {
            self.menu
                .show_at(OpenedAt::for_view(anchor, Point::new(0.0, frame.height)));
        }
    }
}

impl EventHandler for FieldHandler {
    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        if event.kind == PointerKind::Cancel {
            self.touch.cancel();
            self.touch_scrolling = false;
            self.state.borrow_mut().editor.release();

            return EventResult::NONE;
        }

        if !self.enabled() {
            return EventResult::NONE;
        }

        if event.button == PointerButton::Right {
            return self.context_menu_pointer(event);
        }

        if event.button != PointerButton::Left {
            return EventResult::NONE;
        }

        let result = {
            let mut state = self.state.borrow_mut();

            if event.source == PointerSource::Touch {
                match event.kind {
                    PointerKind::Down => {
                        self.touch.begin(event.window_location, ());
                        self.touch_scrolling = false;
                        self.touch_last_y = event.window_location.y;

                        return EventResult {
                            consumed: true,
                            redraw: false,
                            cancellable: true,
                        };
                    }
                    PointerKind::Move => {
                        // Multiline fields scroll internally on vertical finger drags unless
                        // already at an edge (in which case an enclosing ScrollView takes over).
                        match self.touch.check_move_if(
                            event.window_location,
                            DragAxis::Vertical,
                            |_, dy| state.scroll_by(-dy),
                        ) {
                            AxisDragUpdate::Locked(_, ()) => {
                                self.touch_scrolling = true;
                                self.touch_last_y = event.window_location.y;

                                if let (Some(tree), Some(id)) = (state.tree(), state.editor_id) {
                                    tree.invalidate_paint(id);
                                }

                                return EventResult {
                                    consumed: true,
                                    redraw: true,
                                    cancellable: false,
                                };
                            }
                            AxisDragUpdate::Pending => {
                                return EventResult {
                                    consumed: true,
                                    redraw: false,
                                    cancellable: true,
                                };
                            }
                            AxisDragUpdate::Idle => {}
                        }

                        if self.touch_scrolling {
                            let dy = event.window_location.y - self.touch_last_y;

                            self.touch_last_y = event.window_location.y;

                            let moved = state.scroll_by(-dy);

                            if moved && let (Some(tree), Some(id)) = (state.tree(), state.editor_id)
                            {
                                tree.invalidate_paint(id);
                            }

                            return EventResult {
                                consumed: true,
                                redraw: moved,
                                cancellable: false,
                            };
                        }

                        return EventResult::NONE;
                    }
                    PointerKind::Up => {
                        let was_tap = self.touch.take_pending().is_some();

                        self.touch_scrolling = false;

                        if was_tap && contains(frame, event.location) {
                            let byte = state.byte_at(event.location);

                            state
                                .editor
                                .press(byte, event.modifiers.shift, event.click_count);
                            state.editor.release();

                            EventResult {
                                consumed: true,
                                redraw: true,
                                cancellable: false,
                            }
                        } else {
                            return EventResult::consumed();
                        }
                    }
                    PointerKind::Cancel | PointerKind::Hover => return EventResult::NONE,
                }
            } else {
                match event.kind {
                    PointerKind::Down => {
                        let byte = state.byte_at(event.location);

                        state
                            .editor
                            .press(byte, event.modifiers.shift, event.click_count);

                        EventResult {
                            consumed: true,
                            redraw: true,
                            cancellable: false,
                        }
                    }
                    PointerKind::Move => {
                        let byte = state.byte_at(event.location);
                        let moved = state.editor.drag_to(byte);

                        if !state.editor.is_dragging() {
                            return EventResult::NONE;
                        }

                        EventResult {
                            consumed: true,
                            redraw: moved,
                            cancellable: false,
                        }
                    }
                    PointerKind::Up => {
                        state.editor.release();

                        EventResult::consumed()
                    }
                    PointerKind::Cancel | PointerKind::Hover => return EventResult::NONE,
                }
            }
        };

        sync_after_edit(&self.state, false);

        result
    }

    fn hover(&mut self, inside: bool) -> EventResult {
        self.hovered.set(inside);

        EventResult::NONE
    }

    fn hover_delay(&self) -> Option<HoverDelay> {
        Some(HoverDelay::default())
    }

    fn pointer_style(&self, _: Point) -> PointerStyle {
        PointerStyle::Text
    }

    fn scroll(&mut self, event: &ScrollEvent, _: Rect) -> EventResult {
        let scrolled = self.state.borrow_mut().scroll_by(event.dy);

        if scrolled {
            let (tree, id) = {
                let state = self.state.borrow();

                (state.tree(), state.editor_id)
            };

            if let (Some(tree), Some(id)) = (tree, id) {
                tree.invalidate_paint(id);
            }
        }

        EventResult {
            consumed: scrolled,
            redraw: scrolled,
            cancellable: false,
        }
    }

    fn focusable(&self) -> bool {
        self.enabled()
    }

    fn focus(&mut self, focused: bool) -> EventResult {
        {
            let mut state = self.state.borrow_mut();
            let navigated = state.focus.as_ref().is_some_and(FocusManager::navigated);

            state.focused = focused;
            state.input_area = None;
            state.editor.focus_changed(focused, navigated);
        }

        self.focused.set(focused);
        sync_after_edit(&self.state, false);

        EventResult::NONE
    }

    fn key(&mut self, event: &KeyEvent) -> EventResult {
        if !self.enabled() {
            return EventResult::NONE;
        }

        let on_key = self.runtime.on_key.borrow().clone();

        if let Some(filter) = on_key
            && filter(event)
        {
            return EventResult::consumed();
        }

        let shift_f10 = event.key == Key::Function(10) && event.modifiers.shift;

        if event.kind == KeyKind::Down && (event.key == Key::Menu || shift_f10) {
            if self.has_outer_context_menu() {
                return EventResult::NONE;
            }

            self.open_context_menu_below();

            return EventResult::consumed();
        }

        let outcome = {
            let mut state = self.state.borrow_mut();
            let clipboard = state.clipboard.clone();

            state.editor.key(event, &clipboard)
        };

        if outcome.redraw {
            sync_after_edit(&self.state, true);
        }

        if outcome.submit {
            let on_submit = self.runtime.on_submit.borrow().clone();

            if let Some(action) = on_submit {
                action();
            }
        }

        EventResult {
            consumed: outcome.consumed,
            redraw: outcome.redraw,
            cancellable: false,
        }
    }

    fn accepts_text_input(&self) -> bool {
        !self.state.borrow().editor.is_read_only()
    }

    fn secure_text_input(&self) -> bool {
        self.state.borrow().editor.is_secure()
    }

    fn text_input_area(&self) -> Option<(Rect, f32)> {
        self.state.borrow().input_area
    }

    fn text_input(&mut self, event: &TextInputEvent) -> EventResult {
        if !self.enabled() || self.state.borrow().editor.is_read_only() {
            return EventResult::NONE;
        }

        let changed = self.state.borrow_mut().editor.text_input(event);

        if changed {
            sync_after_edit(&self.state, true);
        }

        EventResult {
            consumed: true,
            redraw: changed,
            cancellable: false,
        }
    }
}

/// The box that a field is drawn in: rounded, in the raised surface, with an outline that the pointer
/// darkens and a ring in the tint that shows while it has focus. The sizes are the tokens
/// `classic.*.text_field*`.
#[derive(Debug, Clone, Copy, Default)]
pub struct RoundedBorderTextFieldStyle;

impl TextFieldStyle for RoundedBorderTextFieldStyle {
    fn make_body(&self, field: TextFieldConfiguration) -> View {
        let tokens = crate::controls::control::length_here;
        let radius = tokens("classic.radius.text_field");
        let padding = EdgeInsets::symmetric(
            tokens("classic.padding.text_field.x"),
            tokens("classic.padding.text_field.y"),
        );

        let state = field.clone();
        let fill = Prop::from_environment(move |environment: &EnvironmentValues| {
            let base = environment.color(ThemeColor::SurfaceRaised);

            ShapeStyle::Color(if state.is_enabled() {
                base
            } else {
                base.with_opacity(
                    environment.token_opacity("classic.opacity.disabled.text_field.background"),
                )
            })
        });

        let state = field.clone();
        let outline = Prop::from_environment(move |environment: &EnvironmentValues| {
            let outline = environment.color(ThemeColor::Outline);

            if state.is_hovered() && state.is_enabled() {
                outline.mix(
                    environment.color(ThemeColor::Primary),
                    environment.token_opacity("classic.opacity.hover.text_field.outline"),
                )
            } else {
                outline
            }
        });

        let state = field.clone();
        let ring = Shape::rounded_rectangle(radius + 2.0)
            .stroke_border(
                Prop::from_environment(|environment: &EnvironmentValues| {
                    environment.focus_ring().color
                }),
                tokens("classic.border.text_field_focus_ring"),
            )
            .into_view()
            .padding(tokens("classic.padding.text_field_focus_ring"))
            .opacity(Prop::from_fn(
                move || if state.is_focused() { 1.0 } else { 0.0 },
            ));

        let body = field
            .field()
            .padding_insets(padding)
            .background_in(fill, Shape::rounded_rectangle(radius))
            .overlay(
                Shape::rounded_rectangle(radius)
                    .stroke_border(outline, tokens("classic.border.text_field")),
            );

        ringed(body, ring)
    }
}

/// Just the text, with no box around it.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainTextFieldStyle;

impl TextFieldStyle for PlainTextFieldStyle {
    fn make_body(&self, field: TextFieldConfiguration) -> View {
        field.field()
    }
}

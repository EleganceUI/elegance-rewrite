//! The text field and the text area: a line of text, or several, that the person using the app edits.
//! A style draws the box around the text; the text and the editing are the field's own.

use crate::controls::control::IntoBinding;
use crate::environment::EnvironmentValues;
use crate::environment::clipboard::ClipboardKey;
use crate::environment::environment_ext::EnvironmentExt;
use crate::environment::prop::{IntoProp, Prop};
use crate::events::callback;
use crate::events::event_element::DisabledKey;
use crate::events::focus::{FocusKey, FocusManager};
use crate::events::gestures::{AxisDragTracker, AxisDragUpdate, DragAxis};
use crate::events::target::{EventBinding, HandlerRef};
use crate::events::{
    EventHandler, EventResult, HoverDelay, KeyEvent, PointerEvent, PointerKind, PointerStyle,
    ScrollEvent, TextInputEvent, contains,
};
use crate::graphics::decoration::{DecorationExt, ringed};
use crate::graphics::effects::EffectsExt;
use crate::graphics::paint::DisplayList;
use crate::graphics::shapes::Shape;
use crate::layout::Layout;
use crate::layout::modifiers::ViewExt;
use crate::styles::redacted::{
    RedactedKey, control_placeholder_radius, paint_placeholder, redaction_prop,
};
use crate::styles::theme::{ForegroundKey, ThemeColor, TintKey};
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
use elg_platform::{PointerButton, PointerSource};
use elg_reactive::{Binding, State, untrack};
use std::cell::RefCell;
use std::rc::Rc;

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
    secure: Prop<bool>,
    line_limit: Prop<usize>,
    on_submit: Option<Rc<dyn Fn()>>,
    on_key: Option<KeyFilter>,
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
            secure: Prop::Value(false),
            line_limit: Prop::Value(1),
            on_submit: None,
            on_key: None,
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

    /// More than 1: the field wraps and grows up to this many lines, and then scrolls.
    pub fn line_limit(mut self, lines: impl IntoProp<usize>) -> Self {
        self.line_limit = lines.into_prop();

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
    on_submit: RefCell<Option<Rc<dyn Fn()>>>,
    on_key: RefCell<Option<KeyFilter>>,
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

        state.focus = focus;
        state.tree = Some(context.tree().downgrade());
        state.fonts = untrack(|| environment.get::<FontsKey>());
        state.styler = self.styler.clone();

        let state: Shared = Rc::new(RefCell::new(state));
        let (focused, hovered) = (State::new(false), State::new(false));
        let runtime = Rc::new(FieldRuntime {
            environment: RefCell::new(environment.clone()),
            env_version: State::new(0),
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
        let editor_slot = ViewSlot::new(self.editor_view(&state));
        let configuration = TextFieldConfiguration {
            field: editor_slot.view(),
            focused,
            hovered,
            enabled,
        };
        let style = untrack(|| environment.get::<TextFieldStyleKey>());
        let body = style.0.make_body(configuration);

        let access_state = state.clone();
        let handler: HandlerRef = Rc::new(RefCell::new(FieldHandler {
            state,
            runtime: runtime.clone(),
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
            redacted: None,
        });

        context.bind_as(
            id,
            "enabled",
            Prop::from_environment(|environment| {
                !environment.get::<DisabledKey>() && !environment.get::<RedactedKey>()
            }),
            |element: &mut FieldElement, enabled| {
                element.binding.enabled = enabled;

                Change::None
            },
        );

        context.bind_as(
            id,
            "redacted",
            redaction_prop(),
            |element: &mut FieldElement, redacted| {
                if element.redacted == redacted {
                    return Change::None;
                }

                element.redacted = redacted;

                Change::Paint
            },
        );

        let body = body.lower(&context.with_spacer_axis(None));

        context.tree().attach(id, body);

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
            Prop::from_environment(|environment| {
                !environment.get::<DisabledKey>() && !environment.get::<RedactedKey>()
            }),
        ) {
            return false;
        }

        if !context.rebind::<FieldElement, Option<ShapeStyle>>(id, "redacted", redaction_prop()) {
            return false;
        }

        let (editor_id, restyle) = {
            let mut state = state.borrow_mut();
            let had_styler = state.styler.is_some();

            state.binding = self.text;
            state.clipboard = untrack(|| environment.get::<ClipboardKey>());
            state.focus = untrack(|| environment.get::<FocusKey>());
            state.fonts = untrack(|| environment.get::<FontsKey>());
            state.metrics = metrics_of(&environment);
            state.styler = self.styler.clone();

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

        editor_slot.update(&self.editor_view(&state));

        true
    }
}

impl TextField {
    fn editor_view(&self, state: &Shared) -> View {
        View::new(Editor {
            state: state.clone(),
            placeholder: self.placeholder.clone(),
            text: self.text,
            secure: self.secure.clone(),
            line_limit: self.line_limit.clone(),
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
    redacted: Option<ShapeStyle>,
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
        info.can_focus = state.enabled;
        info.can_set_value = state.enabled;
    }

    fn accessibility_action(
        &mut self,
        action: &crate::accessibility::AccessibilityAction,
    ) -> Option<Box<dyn FnOnce()>> {
        use crate::accessibility::AccessibilityActionKind;

        if action.kind != AccessibilityActionKind::SetValue || !self.state.borrow().enabled {
            return None;
        }

        let (state, text) = (self.state.clone(), action.text.clone());

        Some(Box::new(move || {
            let (changed, binding, tree, id) = {
                let mut state = state.borrow_mut();

                state.editor.replace_all(&text);
                state.restart_blink();
                state.refresh_geometry();

                let changed = state
                    .editor
                    .take_dirty()
                    .then(|| state.editor.text().to_owned());

                (changed, state.binding, state.tree(), state.editor_id)
            };

            if let Some(text) = changed {
                binding.set(text);
            }

            if let (Some(tree), Some(id)) = (tree, id) {
                tree.invalidate_layout(id);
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
        if let Some(fill) = &self.redacted {
            let frame = layout.frame_of(id);

            paint_placeholder(frame, fill, control_placeholder_radius(frame), list);

            return;
        }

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
    secure: Prop<bool>,
    line_limit: Prop<usize>,
    area: bool,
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

        context.bind_as(
            id,
            "font",
            Prop::from_environment(|environment| environment.get::<FontKey>()),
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

        if !self.area {
            self.bind_kind(context, id);
        }

        // The text follows the binding, and a secret wipes the copy that it was given.
        let binding = self.text;

        context.bind_as(
            id,
            "text",
            Prop::from_fn(move || binding.get()),
            |element: &mut EditorElement, value: String| {
                let mut state = element.state.borrow_mut();
                let changed = state.editor.set_text(&value);

                if state.editor.is_secure() {
                    wipe(value);
                }

                if !changed {
                    return Change::None;
                }

                state.restart_blink();
                state.refresh_geometry();

                Change::Layout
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
            Prop::from_environment(|environment| environment.get::<FontKey>()),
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

        if !self.area {
            ok &= context.rebind::<EditorElement, bool>(id, "secure", self.secure.clone());
            ok &= context.rebind::<EditorElement, usize>(id, "line_limit", self.line_limit.clone());
        }

        let binding = self.text;
        ok &= context.rebind::<EditorElement, String>(
            id,
            "text",
            Prop::from_fn(move || binding.get()),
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
                let (dirty, binding) = {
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

                    (dirty, state.binding)
                };

                if let Some(text) = dirty {
                    binding.set(text);
                }

                Change::Layout
            },
        );

        context.bind_as(
            id,
            "line_limit",
            self.line_limit.clone(),
            |element: &mut EditorElement, lines| {
                let (dirty, binding) = {
                    let mut state = element.state.borrow_mut();

                    state.editor.set_max_lines(lines);
                    state.refresh_geometry();

                    let dirty = state
                        .editor
                        .take_dirty()
                        .then(|| state.editor.text().to_owned());

                    (dirty, state.binding)
                };

                if let Some(text) = dirty {
                    binding.set(text);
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

    fn arrange(&mut self, _: &mut Layout<'_>, _: ElementId, bounds: Rect, _: ProposedSize) {
        self.state.borrow_mut().arranged(bounds);
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame = layout.frame_of(id);

        self.state.borrow_mut().paint(list, frame);
    }
}

/// What the pointer and the keys do to a field.
struct FieldHandler {
    state: Shared,
    runtime: Rc<FieldRuntime>,
    focused: State<bool>,
    hovered: State<bool>,
    touch: AxisDragTracker,
    touch_scrolling: bool,
    touch_last_y: f32,
}

impl FieldHandler {
    fn enabled(&self) -> bool {
        let environment = self.runtime.environment.borrow().clone();

        untrack(|| !environment.get::<DisabledKey>() && !environment.get::<RedactedKey>())
    }

    /// What follows from an edit or a move: the app is told of new text, and what is shown is made
    /// again, since the layout of the element does not know that the caret or the text moved.
    fn after(&self) {
        let (text, binding, tree, id) = {
            let mut state = self.state.borrow_mut();

            state.restart_blink();
            state.refresh_geometry();

            let text = state
                .editor
                .take_dirty()
                .then(|| state.editor.text().to_owned());

            (text, state.binding, state.tree(), state.editor_id)
        };

        if let Some(text) = text {
            binding.set(text);
        }

        if let (Some(tree), Some(id)) = (tree, id) {
            tree.invalidate_layout(id);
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

        self.after();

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
        self.after();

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

        let outcome = {
            let mut state = self.state.borrow_mut();
            let clipboard = state.clipboard.clone();

            state.editor.key(event, &clipboard)
        };

        self.after();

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
        true
    }

    fn secure_text_input(&self) -> bool {
        self.state.borrow().editor.is_secure()
    }

    fn text_input_area(&self) -> Option<(Rect, f32)> {
        self.state.borrow().input_area
    }

    fn text_input(&mut self, event: &TextInputEvent) -> EventResult {
        if !self.enabled() {
            return EventResult::NONE;
        }

        self.state.borrow_mut().editor.text_input(event);
        self.after();

        EventResult {
            consumed: true,
            redraw: true,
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
                    environment.get::<TintKey>()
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

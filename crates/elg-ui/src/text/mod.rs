//! The text view: a string in a font and a colour, laid out in the room it is given.

pub(crate) mod bundled;
pub(crate) mod editor;
pub(crate) mod field_state;
pub(crate) mod font;
pub(crate) mod run_style;
pub(crate) mod selection;
pub(crate) mod sources;
pub(crate) mod styled_text;
pub(crate) mod text_field;
pub(crate) mod typography;
#[allow(dead_code)]
pub(crate) mod wipe;

use crate::environment::EnvironmentValues;
use crate::environment::prop::{IntoProp, Prop};
use crate::events::event_element::{DisabledKey, InControlKey, PointerStyleGivenKey};
use crate::events::focus::FocusKey;
use crate::events::target::EventBinding;
use crate::events::{EventHandler, EventResult, PointerEvent, PointerKind, PointerStyle, contains};
use crate::graphics::paint::DisplayList;
use crate::layout::Layout;
use crate::styles::theme::ForegroundKey;
use crate::text::font::{Font, Fonts, FontsKey, Weight};
use crate::text::selection::{Selectable, SelectionSlot, selection_color};
use crate::text::typography::{
    FontOverrides, LayoutCache, LayoutCacheKey, LineHeight, TextShadowOptions, TextStyle,
    TextStyleOverrides, text_stroke_prop,
};
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_animation::Animated;
use elg_geometry::{CornerRadii, Point, ProposedSize, Rect, Size};
use elg_paint::{Color, ShapeStyle, TextShadow};
use elg_platform::{PointerButton, PointerSource};
use elg_reactive::untrack;
use elg_render::display::{Command, GlyphRun, RectCommand, TextLook, run_lines};
use elg_text::{
    FieldKind, FontFeature, LayoutOptions, TextLayout, TruncationMode, paragraph_around,
    word_around,
};
use std::cell::RefCell;
use std::rc::Rc;

pub use elg_text::{
    FontFeature as TextFontFeature, TextAlignment, TruncationMode as TextTruncationMode,
};

/// A run of text in the font and the foreground colour of its environment, unless it is given
/// others.
#[derive(Clone, PartialEq)]
pub struct Text {
    content: Prop<String>,
    font: FontOverrides,
    foreground: Option<Prop<Color>>,
    style: TextStyleOverrides,
    selectable: Option<Prop<bool>>,
}

#[crate::dot_helpers]
impl Text {
    pub fn new(content: impl IntoProp<String>) -> Self {
        Self {
            content: content.into_prop(),
            font: FontOverrides::default(),
            foreground: None,
            style: TextStyleOverrides::default(),
            selectable: None,
        }
    }

    /// The font of this text, whatever the environment says.
    pub fn font(mut self, font: impl IntoProp<Font>) -> Self {
        self.font.font = Some(font.into_prop());

        self
    }

    /// The weight of the font of this text, which keeps its size and family.
    pub fn font_weight(mut self, weight: impl IntoProp<Weight>) -> Self {
        self.font.weight = Some(weight.into_prop());

        self
    }

    pub fn bold(self) -> Self {
        self.font_weight(Weight::Bold)
    }

    /// Sets whether this text uses an italic face, keeping its family, size, and weight.
    pub fn italic(mut self, italic: impl IntoProp<bool>) -> Self {
        self.font.italic = Some(italic.into_prop());

        self
    }

    /// Uses tabular (equal-width) figures (`tnum = 1`) for this text.
    pub fn monospaced_digits(self) -> Self {
        self.font_feature(FontFeature::TABULAR_FIGURES)
    }

    /// Enables or configures an OpenType feature for this text.
    pub fn font_feature(mut self, feature: impl IntoProp<FontFeature>) -> Self {
        let feature = feature.into_prop();
        let prop = match feature.static_value() {
            Some(&value) => Prop::Value(vec![value]),
            None => Prop::from_environment(move |environment| vec![feature.get(environment)]),
        };

        self.font.features.push(prop);

        self
    }

    /// Configures multiple OpenType features for this text.
    pub fn font_features(mut self, features: impl IntoProp<Vec<FontFeature>>) -> Self {
        self.font.features.push(features.into_prop());

        self
    }

    /// The colour of this text, whatever the environment says.
    pub fn foreground_style(mut self, color: impl IntoProp<Color>) -> Self {
        self.foreground = Some(color.into_prop());

        self
    }

    /// Draws an underline beneath this text while `underline` is true.
    pub fn underline(mut self, underline: impl IntoProp<bool>) -> Self {
        self.style.underline = Some(underline.into_prop());

        self
    }

    /// Draws a strikethrough line across this text while `strikethrough` is true.
    pub fn strikethrough(mut self, strikethrough: impl IntoProp<bool>) -> Self {
        self.style.strikethrough = Some(strikethrough.into_prop());

        self
    }

    /// Draws a shadow behind the glyphs of this text.
    pub fn text_shadow(mut self, shadow: impl IntoProp<TextShadow>) -> Self {
        self.style.shadow = Some(shadow.into_prop());

        self
    }

    /// Draws a shadow behind the glyphs of this text configured from [`TextShadowOptions`].
    pub fn text_shadow_with(
        self,
        options: impl FnOnce(TextShadowOptions) -> TextShadowOptions,
    ) -> Self {
        self.text_shadow(options(TextShadowOptions::default()).shadow)
    }

    /// Draws an outline of `color` and `width` points around the glyphs of this text.
    pub fn text_stroke(mut self, color: impl IntoProp<Color>, width: impl IntoProp<f32>) -> Self {
        self.style.stroke = Some(text_stroke_prop(color, width));

        self
    }

    /// Alias for [`text_stroke`](Self::text_stroke).
    pub fn text_outline(self, color: impl IntoProp<Color>, width: impl IntoProp<f32>) -> Self {
        self.text_stroke(color, width)
    }

    /// At most this many lines, cut with an ellipsis when there is more. 0 is no limit.
    pub fn line_limit(mut self, lines: impl IntoProp<usize>) -> Self {
        self.style.line_limit = Some(lines.into_prop());

        self
    }

    /// Where the lines are in the room of the text, when it has several.
    pub fn multiline_text_alignment(mut self, alignment: impl IntoProp<TextAlignment>) -> Self {
        self.style.alignment = Some(alignment.into_prop());

        self
    }

    /// Extra vertical space between consecutive lines, in points.
    pub fn line_spacing(mut self, spacing: impl IntoProp<f32>) -> Self {
        self.style.line_spacing = Some(spacing.into_prop());

        self
    }

    /// Explicit line box height in points, vertically centered with symmetric half-leading.
    pub fn line_height(mut self, height: impl IntoProp<f32>) -> Self {
        let height = height.into_prop();
        self.style.line_height = Some(match height.static_value() {
            Some(&value) => Prop::Value(LineHeight::Exact(value)),
            None => Prop::from_environment(move |environment| {
                LineHeight::Exact(height.get(environment))
            }),
        });

        self
    }

    /// Multiplier applied to the font's natural line height, with symmetric half-leading.
    pub fn line_height_multiple(mut self, multiple: impl IntoProp<f32>) -> Self {
        let multiple = multiple.into_prop();
        self.style.line_height = Some(match multiple.static_value() {
            Some(&value) => Prop::Value(LineHeight::Multiple(value)),
            None => Prop::from_environment(move |environment| {
                LineHeight::Multiple(multiple.get(environment))
            }),
        });

        self
    }

    /// Extra horizontal space between character clusters, in points. Positive widens, negative
    /// tightens.
    pub fn tracking(mut self, tracking: impl IntoProp<f32>) -> Self {
        self.style.tracking = Some(tracking.into_prop());

        self
    }

    /// Where an ellipsis is placed when this text exceeds its line limit or maximum height.
    pub fn truncation_mode(mut self, mode: impl IntoProp<TruncationMode>) -> Self {
        self.style.truncation_mode = Some(mode.into_prop());

        self
    }

    /// Lets the person using the app select the text, while `selectable` is true.
    ///
    /// Pressing on the text and dragging selects what the pointer goes over, even outside the text;
    /// Shift with a press moves the end of the selection of the text that has one; a double press
    /// selects a word, and a triple press the paragraph. The selection is shown behind the text and
    /// is copied with the primary modifier (Command on macOS, Control elsewhere) and C; with A
    /// instead it takes in all of the text. It is given up by a press anywhere else in the window,
    /// and when the text changes, or is no longer selectable. Inside a control, which takes the
    /// presses on its views, the text is not selectable.
    pub fn selectable(mut self, selectable: impl IntoProp<bool>) -> Self {
        self.selectable = Some(selectable.into_prop());

        self
    }
}

impl IntoView for Text {
    fn into_view(self) -> View {
        View::new(self)
    }
}

/// What a `Text` knows, shared by its element, which draws it, and its handler, which selects in
/// it from where the dispatcher calls it, outside the tree.
struct TextData {
    content: String,
    font: Font,
    /// Glides when it is set in an animation.
    color: Animated<Color>,
    fonts: Option<Fonts>,
    style: TextStyle,
    /// Whether presses select in it now.
    selectable: bool,
    /// Where the pointer shape is left to the view around the text.
    style_given: bool,
    /// The anchor and the end of the selection. None when the text is not the window's selected
    /// one; equal when it is and nothing is selected.
    selection: Option<(usize, usize)>,
    dragging: bool,
    highlight: Color,
    /// How wide the text was drawn last, which is what a selection of all of it is laid out in.
    width: f32,
    id: Option<ElementId>,
    slot: Option<SelectionSlot>,
    /// The layouts made lately, newest first: measuring, placing and painting ask for the same text at the
    /// same width again and again.
    layouts: LayoutCache,
}

impl TextData {
    /// The text laid out in `width`. None when no font is registered for it.
    fn laid_out(&self, width: Option<f32>) -> Option<Rc<TextLayout>> {
        let fonts = self.fonts.as_ref()?;
        let font = fonts.resolve(&self.font)?;
        let width = width.filter(|width| width.is_finite());
        let size = self.font.size();
        let epoch = fonts.library().epoch();
        let key = LayoutCacheKey {
            content: &self.content,
            font,
            size: size.to_bits(),
            style: self.style.layout_key(),
            features: self.font.font_features(),
            width: width.map(f32::to_bits),
            epoch,
        };

        self.layouts.get_or_insert(key, || {
            let mut options = LayoutOptions::new(font, size);

            options.max_width = width;
            self.style.apply(&self.font, &mut options);

            fonts.library().layout(&self.content, &options)
        })
    }

    /// The selected bytes, from the start to the end; none when nothing is selected.
    fn range(&self) -> Option<(usize, usize)> {
        let (anchor, end) = self.selection?;

        (anchor != end).then(|| (anchor.min(end), anchor.max(end)))
    }

    /// The position of the caret nearest `location`, which is in the window, when the text is in
    /// `frame`.
    fn position_at(&self, location: Point, frame: Rect) -> Option<usize> {
        let layout = self.laid_out(Some(frame.width))?;
        let local = Point::new(location.x - frame.x, location.y - frame.y);

        Some(layout.offset_at(local, frame.width, self.style.alignment))
    }

    /// The selection is given up, and the window is told it has no selected text if it was this.
    fn clear_selection(&mut self) {
        self.selection = None;
        self.dragging = false;

        if let (Some(slot), Some(id)) = (&self.slot, self.id) {
            slot.forget(id);
        }
    }
}

impl Selectable for RefCell<TextData> {
    fn selected_text(&self) -> Option<String> {
        let data = self.borrow();
        let (start, end) = data.range()?;

        data.content.get(start..end).map(str::to_owned)
    }

    fn select_all(&self) -> bool {
        let mut data = self.borrow_mut();

        let Some(layout) = data.laid_out(Some(data.width)) else {
            return false;
        };

        let stops = layout.caret_stops();
        let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
            return false;
        };

        data.selection = Some((first.byte, last.byte));

        true
    }

    fn clear(&self) {
        let mut data = self.borrow_mut();

        data.selection = None;
        data.dragging = false;
    }
}

struct TextElement {
    data: Rc<RefCell<TextData>>,
    binding: EventBinding,
}

impl ElementKind for TextElement {
    fn name(&self) -> &'static str {
        "Text"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        let data = self.data.borrow();
        let color = data.color.current();

        out.detail = crate::accessibility::inspect::detail_of(&data.content);
        out.property(
            "font",
            format!(
                "{} {:.1} ({:?}{})",
                data.font.family(),
                data.font.size(),
                data.font.font_weight(),
                if data.font.is_italic() { " italic" } else { "" }
            ),
        );
        out.property("alignment", format!("{:?}", data.style.alignment));
        out.property(
            "line limit",
            if data.style.line_limit == 0 {
                "none".to_owned()
            } else {
                data.style.line_limit.to_string()
            },
        );
        if data.style.tracking != 0.0 {
            out.property("tracking", format!("{:.2}", data.style.tracking));
        }
        if data.style.line_spacing != 0.0 {
            out.property("line spacing", format!("{:.1}", data.style.line_spacing));
        }
        if let Some(lh) = data.style.line_height {
            out.property("line height", format!("{lh:?}"));
        }
        if data.style.truncation_mode != TruncationMode::Tail {
            out.property("truncation", format!("{:?}", data.style.truncation_mode));
        }
        if let Some(shadow) = data.style.shadow {
            out.property(
                "text shadow",
                format!("r {:.1} ({:.1}, {:.1})", shadow.radius, shadow.x, shadow.y),
            );
            out.swatch("text shadow color", shadow.color);
        }
        if let Some(stroke) = data.style.stroke {
            out.property("text stroke", format!("{:.1}", stroke.width));
            out.swatch("text stroke color", stroke.color);
        }
        out.swatch("color", color);
        if data.color.animating() {
            out.badges.animating = true;
        }
    }

    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        let data = self.data.borrow();

        // Icons are for the eye, and what is empty has nothing to read.
        if data.content.is_empty() || data.font.family().starts_with("elg.icons.") {
            info.hidden = true;

            return;
        }

        info.role = crate::accessibility::AccessRole::Label;
        info.label = data.content.clone();
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        self.data
            .borrow()
            .laid_out(proposal.width)
            .map_or_else(Size::default, |layout| layout.size())
    }

    fn text_baseline(
        &mut self,
        _: &mut Layout<'_>,
        _: ElementId,
        proposal: ProposedSize,
        last: bool,
    ) -> Option<f32> {
        let layout = self.data.borrow().laid_out(proposal.width)?;

        Some(if last {
            layout.last_baseline()
        } else {
            layout.first_baseline()
        })
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame: Rect = layout.frame_of(id);
        let mut data = self.data.borrow_mut();

        data.width = frame.width;

        let (Some(fonts), Some(text)) = (&data.fonts, data.laid_out(Some(frame.width))) else {
            return;
        };

        if data.selectable
            && let Some((start, end)) = data.range()
        {
            let rects = text.selection_rects(
                start,
                end,
                &data.content,
                frame.width,
                data.style.alignment,
                data.font.size(),
            );

            for rect in rects {
                list.commands.push(Command::Rect(RectCommand {
                    rect: Rect::new(frame.x + rect.x, frame.y + rect.y, rect.width, rect.height),
                    radii: CornerRadii::all(0.0),
                    fill: ShapeStyle::Color(data.highlight),
                    border: Color::new(0.0, 0.0, 0.0, 0.0),
                    border_width: 0.0,
                }));
            }
        }

        let color = data.color.current();
        let origin = Point::new(frame.x, frame.y);

        let look = TextLook::decorated(color, data.style.underline, data.style.strikethrough)
            .with_shadow(data.style.shadow)
            .with_stroke(data.style.stroke);

        if data.style.underline || data.style.strikethrough {
            list.commands.extend(run_lines(
                &text,
                &look,
                origin,
                frame.width,
                data.style.alignment,
                list.scale,
            ));
        }

        let drawn = GlyphRun::from_layout_with(
            fonts.library(),
            &text,
            FieldKind::Multi,
            data.font.size(),
            &look,
            origin,
            frame.width,
            data.style.alignment,
            list.scale,
        );

        list.commands.extend(drawn);
        list.animating |= data.color.animating();
    }

    fn hit(
        &mut self,
        layout: &mut Layout<'_>,
        id: ElementId,
        point: Point,
        _path: &mut Vec<ElementId>,
    ) -> bool {
        // Hit anywhere in its frame, as a view around it with a click is.
        contains(layout.frame_of(id), point)
    }

    fn event_binding(&self) -> Option<EventBinding> {
        self.data.borrow().selectable.then(|| self.binding.clone())
    }
}

/// The handler of the presses that select in a text.
struct TextSelector {
    data: Rc<RefCell<TextData>>,
}

impl TextSelector {
    fn press(&self, event: &PointerEvent, frame: Rect) -> EventResult {
        let (id, slot) = {
            let data = self.data.borrow();

            (data.id, data.slot.clone())
        };

        let Some(id) = id else {
            return EventResult::NONE;
        };

        {
            let mut data = self.data.borrow_mut();

            let Some(at) = data.position_at(event.location, frame) else {
                return EventResult::NONE;
            };

            data.width = frame.width;
            data.dragging = false;

            if event.click_count >= 3 {
                data.select_around(at, paragraph_around, frame.width);
            } else if event.click_count == 2 {
                data.select_around(at, word_around, frame.width);
            } else {
                let selected_here = slot.as_ref().and_then(SelectionSlot::selected) == Some(id);
                let extends = event.modifiers.shift && selected_here && data.selection.is_some();
                let anchor = match data.selection {
                    Some((anchor, _)) if extends => anchor,
                    _ => at,
                };

                data.selection = Some((anchor, at));
                data.dragging = true;
            }
        }

        if let Some(slot) = slot {
            slot.begin(id, self.data.clone());
        }

        // Taken for good: only gestures of high priority can take the press from it.
        EventResult {
            consumed: true,
            redraw: true,
            cancellable: false,
        }
    }

    fn follow(&self, event: &PointerEvent, frame: Rect) -> EventResult {
        let mut data = self.data.borrow_mut();

        if !data.dragging || !data.selectable {
            return EventResult::NONE;
        }

        let Some(at) = data.position_at(event.location, frame) else {
            return EventResult::NONE;
        };

        let changed = data.selection.is_some_and(|(_, end)| end != at);

        if let Some((anchor, _)) = data.selection {
            data.selection = Some((anchor, at));
        }

        EventResult {
            consumed: true,
            redraw: changed,
            cancellable: false,
        }
    }
}

impl TextData {
    /// Selects what `around` finds around the position `at`, as whole characters of the layout.
    fn select_around(&mut self, at: usize, around: fn(&str, usize) -> (usize, usize), width: f32) {
        let (begin, end) = around(&self.content, at);

        let Some(layout) = self.laid_out(Some(width)) else {
            return;
        };

        self.selection = Some((layout.snapped(begin, false), layout.snapped(end, true)));
    }
}

impl EventHandler for TextSelector {
    fn pointer(&mut self, event: &PointerEvent, frame: Rect) -> EventResult {
        match event.kind {
            PointerKind::Down if event.button == PointerButton::Left => {
                // Single-finger drag over selectable text should scroll enclosing scroll views;
                // double/triple tap selects word/paragraph.
                if event.source == PointerSource::Touch && event.click_count < 2 {
                    return EventResult::NONE;
                }

                let mut result = self.press(event, frame);

                if event.source == PointerSource::Touch {
                    result.cancellable = true;
                }

                result
            }
            PointerKind::Move => self.follow(event, frame),
            PointerKind::Up | PointerKind::Cancel => {
                let mut data = self.data.borrow_mut();

                if std::mem::take(&mut data.dragging) && event.kind == PointerKind::Up {
                    return EventResult::consumed();
                }

                EventResult::NONE
            }
            _ => EventResult::NONE,
        }
    }

    fn pointer_style(&self, _: Point) -> PointerStyle {
        let data = self.data.borrow();

        if data.selectable && !data.style_given {
            PointerStyle::Text
        } else {
            PointerStyle::Automatic
        }
    }
}

/// What a change of text makes: its size may be different.
fn relayout<T: PartialEq>(slot: &mut T, value: T) -> Change {
    if *slot == value {
        Change::None
    } else {
        *slot = value;

        Change::Layout
    }
}

impl ViewNode for Text {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        crate::view::same_kind(self, other)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn is_text(&self) -> bool {
        true
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let fonts = untrack(|| context.environment().get::<FontsKey>());
        let slot = untrack(|| context.environment().get::<FocusKey>())
            .map(|focus| focus.selection().clone());
        let data = Rc::new(RefCell::new(TextData {
            content: String::new(),
            font: Font::default(),
            color: Animated::new(Color::BLACK),
            fonts,
            style: TextStyle::default(),
            selectable: false,
            style_given: false,
            selection: None,
            dragging: false,
            highlight: Color::BLACK,
            width: 0.0,
            id: None,
            slot,
            layouts: LayoutCache::default(),
        }));
        let handler: crate::events::target::HandlerRef =
            Rc::new(RefCell::new(TextSelector { data: data.clone() }));
        let id = context.tree().insert(TextElement {
            data: data.clone(),
            binding: EventBinding {
                handler,
                enabled: true,
                filtered: true,
                environment: context.environment().clone(),
            },
        });

        data.borrow_mut().id = Some(id);

        context.bind_as(
            id,
            "content",
            self.content.clone(),
            |text: &mut TextElement, content| {
                let mut data = text.data.borrow_mut();

                if data.content == content {
                    return Change::None;
                }

                data.content = content;
                data.clear_selection();

                // Characters cannot morph, so where they go is not glided to.
                Change::LayoutSnapping
            },
        );

        context.bind_as(
            id,
            "font",
            self.font.resolve_prop(),
            |text: &mut TextElement, font| relayout(&mut text.data.borrow_mut().font, font),
        );

        context.bind_as(
            id,
            "typography",
            self.style.resolve_prop(),
            |text: &mut TextElement, style| {
                let mut data = text.data.borrow_mut();

                if data.style == style {
                    return Change::None;
                }

                let relayout = data.style.layout_differs(&style);
                data.style = style;

                if relayout {
                    Change::Layout
                } else {
                    Change::Paint
                }
            },
        );

        context.bind_animated_as(
            id,
            "color",
            self.color_prop(),
            |text: &mut TextElement, color, animation| {
                let mut data = text.data.borrow_mut();

                crate::graphics::effects::glide(&mut data.color, color, animation)
            },
        );

        self.bind_selection(context, id);

        id
    }

    /// Gives the text its new content, font, typography, colour, and selectability. Only changing
    /// whether selection is enabled at all rebuilds the element.
    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Text>()) else {
            return false;
        };

        if self.selectable.is_some() != old.selectable.is_some() {
            return false;
        }

        let mut updated =
            context.rebind::<TextElement, String>(id, "content", self.content.clone());

        if self.font != old.font {
            updated &= context.rebind::<TextElement, Font>(id, "font", self.font.resolve_prop());
        }

        if self.style != old.style {
            updated &= context.rebind::<TextElement, TextStyle>(
                id,
                "typography",
                self.style.resolve_prop(),
            );
        }

        if self.foreground != old.foreground {
            updated &= context.rebind::<TextElement, Color>(id, "color", self.color_prop());
        }

        if let Some(own) = self
            .selectable
            .as_ref()
            .filter(|_| self.selectable != old.selectable)
        {
            updated &= context.rebind::<TextElement, bool>(id, "selectable", selectable_prop(own));
        }

        updated
    }
}

/// Whether the text can be selected, where `own` says it can be.
fn selectable_prop(own: &Prop<bool>) -> Prop<bool> {
    let own = own.clone();

    Prop::from_environment(move |environment: &EnvironmentValues| {
        own.get(environment)
            && !environment.get::<DisabledKey>()
            && !environment.get::<InControlKey>()
    })
}

#[crate::dot_helpers]
impl Text {
    /// The colour: the text's own, or the environment's foreground.
    fn color_prop(&self) -> Prop<Color> {
        let own_color = self.foreground.clone();

        Prop::from_environment(move |environment: &EnvironmentValues| match &own_color {
            Some(color) => color.get(environment),
            None => environment.get::<ForegroundKey>(),
        })
    }

    fn bind_selection(&self, context: &LowerContext, id: ElementId) {
        let Some(own) = self.selectable.as_ref() else {
            return;
        };

        context.bind_as(
            id,
            "selectable",
            selectable_prop(own),
            |text: &mut TextElement, selectable| {
                let mut data = text.data.borrow_mut();

                if data.selectable == selectable {
                    return Change::None;
                }

                data.selectable = selectable;

                if !selectable {
                    data.clear_selection();
                }

                Change::Paint
            },
        );

        context.bind(
            id,
            Prop::from_environment(selection_color),
            |text: &mut TextElement, color| {
                let mut data = text.data.borrow_mut();

                if data.highlight == color {
                    Change::None
                } else {
                    data.highlight = color;

                    Change::Paint
                }
            },
        );

        context.bind(
            id,
            Prop::from_environment(|environment: &EnvironmentValues| {
                environment.get::<PointerStyleGivenKey>()
            }),
            |text: &mut TextElement, given| {
                text.data.borrow_mut().style_given = given;

                Change::None
            },
        );
    }
}

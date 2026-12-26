//! Design tokens: named colours, fills, opacities, lengths, font sizes, font weights and shadows,
//! the set that is shipped, and how views read them and replace them.
//!
//! Reading is by name and for the colour scheme of the environment, through [`EnvironmentValues`],
//! which is not `Send`: a token cannot be read off the UI thread.

#[rustfmt::skip]
mod default_tokens;

use crate::environment::prop::{IntoProp, Prop};
use crate::environment::{EnvironmentKey, EnvironmentValues};
use crate::styles::theme::{ColorScheme, ColorSchemeKey, Theme};
use crate::tree::ElementId;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::throw_usage;
use elg_paint::Color;
use elg_reactive::{Computed, untrack};
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// A value of the table of shipped tokens.
#[derive(Clone, Copy)]
pub(crate) enum Value {
    Colour(u32),
    Opacity(f32),
    Fill(&'static [(u32, f32)]),
    Length(f32),
    FontSize(f32),
    FontWeight(u16),
    Shadow {
        x: f32,
        y: f32,
        blur: f32,
        color: u32,
        opacity: f32,
    },
}

/// How the table gives a token: one value for both schemes, or one for each.
pub(crate) enum Def {
    Both(Value),
    Schemes(Value, Value),
}

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Colour,
    Fill,
    Opacity,
    Length,
    FontSize,
    FontWeight,
    Shadow,
}

/// A shadow as a token gives it: where, how blurred, and in which colour and opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowToken {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub color: Color,
    pub opacity: f32,
}

/// One layer of a fill token: a colour drawn over the layers below it, at an opacity that multiplies
/// the colour's own alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FillLayer {
    pub color: Color,
    /// From 0 to 1.
    pub opacity: f32,
}

impl FillLayer {
    pub fn new(color: Color, opacity: f32) -> Self {
        Self { color, opacity }
    }
}

/// The value of a token for one colour scheme.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenValue {
    Colour(Color),
    /// Layers from the bottom to the top, each a colour and an opacity.
    Fill(Vec<(Color, f32)>),
    Opacity(f32),
    Length(f32),
    FontSize(f32),
    /// 100 to 900.
    FontWeight(u16),
    Shadow(ShadowToken),
}

impl TokenValue {
    pub fn kind(&self) -> TokenKind {
        match self {
            Self::Colour(_) => TokenKind::Colour,
            Self::Fill(_) => TokenKind::Fill,
            Self::Opacity(_) => TokenKind::Opacity,
            Self::Length(_) => TokenKind::Length,
            Self::FontSize(_) => TokenKind::FontSize,
            Self::FontWeight(_) => TokenKind::FontWeight,
            Self::Shadow(_) => TokenKind::Shadow,
        }
    }
}

/// A colour from red, green, blue and alpha bytes in one number.
fn colour_of(rgba: u32) -> Color {
    let byte = |shift: u32| ((rgba >> shift) & 0xFF) as f32 / 255.0;

    Color::new(byte(24), byte(16), byte(8), byte(0))
}

impl From<Value> for TokenValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Colour(rgba) => Self::Colour(colour_of(rgba)),
            Value::Opacity(opacity) => Self::Opacity(opacity),
            Value::Fill(layers) => Self::Fill(
                layers
                    .iter()
                    .map(|(base, opacity)| (colour_of(*base), *opacity))
                    .collect(),
            ),
            Value::Length(length) => Self::Length(length),
            Value::FontSize(size) => Self::FontSize(size),
            Value::FontWeight(weight) => Self::FontWeight(weight),
            Value::Shadow {
                x,
                y,
                blur,
                color,
                opacity,
            } => Self::Shadow(ShadowToken {
                x,
                y,
                blur,
                color: colour_of(color),
                opacity,
            }),
        }
    }
}

/// The one colour, with an alpha, that the layers of a fill make when each is drawn over the one
/// below it, in straight alpha on sRGB values.
fn flattened(layers: &[(Color, f32)]) -> Color {
    let (mut r, mut g, mut b, mut a) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);

    for (base, opacity) in layers {
        let source = base.a * opacity;
        let alpha = source + a * (1.0 - source);

        if alpha > 0.0 {
            let mix = |source_channel: f32, below: f32| {
                (source_channel * source + below * a * (1.0 - source)) / alpha
            };

            (r, g, b) = (mix(base.r, r), mix(base.g, g), mix(base.b, b));
        }

        a = alpha;
    }

    Color::new(r, g, b, a)
}

/// A token: its value for the light scheme and for the dark one, of one kind.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    light: TokenValue,
    dark: TokenValue,
}

impl Token {
    pub fn kind(&self) -> TokenKind {
        self.light.kind()
    }

    pub fn value(&self, scheme: ColorScheme) -> &TokenValue {
        match scheme {
            ColorScheme::Light => &self.light,
            ColorScheme::Dark => &self.dark,
        }
    }
}

/// What is wrong with a value that is not in the range of its kind.
fn out_of_range(value: &TokenValue) -> Option<&'static str> {
    let opacity_in_range = |opacity: f32| (0.0..=1.0).contains(&opacity);
    let number = |number: f32| number.is_finite();

    match value {
        TokenValue::Opacity(opacity) if !opacity_in_range(*opacity) => {
            Some("has an opacity that is not from 0 to 1")
        }
        TokenValue::Length(length) if !number(*length) => Some("has a length that is not a number"),
        TokenValue::FontSize(size) if !number(*size) => {
            Some("has a font size that is not a number")
        }
        TokenValue::FontWeight(weight) if !(100..=900).contains(weight) => {
            Some("has a font weight that is not from 100 to 900")
        }
        TokenValue::Fill(layers) if layers.is_empty() => Some("has a fill with no layer"),
        TokenValue::Fill(layers) if layers.iter().any(|(_, o)| !opacity_in_range(*o)) => {
            Some("has a layer with an opacity that is not from 0 to 1")
        }
        TokenValue::Shadow(shadow)
            if !opacity_in_range(shadow.opacity)
                || ![shadow.x, shadow.y, shadow.blur].into_iter().all(number) =>
        {
            Some("has a shadow with a value that is not a number or an opacity not from 0 to 1")
        }
        _ => None,
    }
}

/// The value of a fill token of `layers`.
fn fill_value(layers: &[FillLayer]) -> TokenValue {
    TokenValue::Fill(
        layers
            .iter()
            .map(|layer| (layer.color, layer.opacity))
            .collect(),
    )
}

/// Whether `name` is made of lowercase letters, digits and `_`, in parts separated by `.`.
fn is_token_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// Tokens with different names. Made to replace tokens of the views below one view, or to be the
/// shipped set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TokenSet {
    tokens: BTreeMap<String, Token>,
}

#[crate::dot_helpers]
impl TokenSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a token with a value for each colour scheme, which are of one kind.
    ///
    /// Panics with a usage error for a name that is not a token name, one that is in the set
    /// already, and values of two kinds.
    pub fn token_schemes(mut self, name: &str, light: TokenValue, dark: TokenValue) -> Self {
        if !is_token_name(name) {
            throw_usage(format!(
                "`{name}` is not a token name: lowercase letters, digits and `_`, in parts separated by `.`"
            ));
        }

        for value in [&light, &dark] {
            if let Some(problem) = out_of_range(value) {
                throw_usage(format!("the token `{name}` {problem}"));
            }
        }

        if light.kind() != dark.kind() {
            throw_usage(format!(
                "the token `{name}` has values of two kinds for the two colour schemes"
            ));
        }

        if self.tokens.contains_key(name) {
            throw_usage(format!(
                "the token `{name}` is given twice in one token set"
            ));
        }

        self.tokens.insert(name.to_owned(), Token { light, dark });

        self
    }

    /// Adds a token with one value for both colour schemes.
    pub fn token(self, name: &str, value: TokenValue) -> Self {
        self.token_schemes(name, value.clone(), value)
    }

    pub fn colour(self, name: &str, color: Color) -> Self {
        self.token(name, TokenValue::Colour(color))
    }

    /// Adds a colour token with separate values for the light and dark schemes.
    pub fn colour_schemes(self, name: &str, light: Color, dark: Color) -> Self {
        self.token_schemes(name, TokenValue::Colour(light), TokenValue::Colour(dark))
    }

    pub fn opacity(self, name: &str, opacity: f32) -> Self {
        self.token(name, TokenValue::Opacity(opacity))
    }

    /// Adds an opacity token with separate values for the light and dark schemes.
    pub fn opacity_schemes(self, name: &str, light: f32, dark: f32) -> Self {
        self.token_schemes(name, TokenValue::Opacity(light), TokenValue::Opacity(dark))
    }

    pub fn length(self, name: &str, length: f32) -> Self {
        self.token(name, TokenValue::Length(length))
    }

    /// Adds a length token with separate values for the light and dark schemes.
    pub fn length_schemes(self, name: &str, light: f32, dark: f32) -> Self {
        self.token_schemes(name, TokenValue::Length(light), TokenValue::Length(dark))
    }

    pub fn font_size(self, name: &str, size: f32) -> Self {
        self.token(name, TokenValue::FontSize(size))
    }

    pub fn font_weight(self, name: &str, weight: u16) -> Self {
        self.token(name, TokenValue::FontWeight(weight))
    }

    /// Adds a fill token: layers from the bottom to the top, which are read as the one colour that
    /// they make. Panics with a usage error for no layer, as for any other value out of range.
    pub fn fill(self, name: &str, layers: &[FillLayer]) -> Self {
        self.token(name, fill_value(layers))
    }

    /// Adds a fill token with layers for each colour scheme.
    pub fn fill_schemes(self, name: &str, light: &[FillLayer], dark: &[FillLayer]) -> Self {
        self.token_schemes(name, fill_value(light), fill_value(dark))
    }

    /// Adds a shadow token.
    pub fn shadow(self, name: &str, shadow: ShadowToken) -> Self {
        self.token(name, TokenValue::Shadow(shadow))
    }

    /// Adds a shadow token with a shadow for each colour scheme.
    pub fn shadow_schemes(self, name: &str, light: ShadowToken, dark: ShadowToken) -> Self {
        self.token_schemes(name, TokenValue::Shadow(light), TokenValue::Shadow(dark))
    }

    pub fn get(&self, name: &str) -> Option<&Token> {
        self.tokens.get(name)
    }

    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.tokens.keys().map(String::as_str)
    }

    /// The tokens that are shipped: every token of the design set, and every token of the classic
    /// set whose name the design set does not have.
    fn shipped() -> Self {
        let mut tokens = BTreeMap::new();

        for (name, def) in default_tokens::DESIGN.iter().chain(default_tokens::CLASSIC) {
            let (light, dark) = match def {
                Def::Both(value) => (*value, *value),
                Def::Schemes(light, dark) => (*light, *dark),
            };

            tokens.entry((*name).to_owned()).or_insert(Token {
                light: light.into(),
                dark: dark.into(),
            });
        }

        Self { tokens }
    }
}

struct Layer {
    set: TokenSet,
    below: Option<Tokens>,
    /// The theme these tokens make, once it is asked for.
    theme: OnceCell<Theme>,
}

/// The tokens of an environment: the shipped ones, with the replacements of the views above, the
/// nearest first.
///
/// # Stability and extension contract
///
/// - Shipped token names use dot-separated lowercase segments (for example `color.accent`,
///   `classic.radius.button`) and preserve their [`TokenKind`] across minor releases.
/// - Overrides installed with [`.tokens(...)`](TokensExt::tokens) layer on top of outer tokens:
///   existing tokens must keep their [`TokenKind`], and application-defined tokens must use the
///   `app.` prefix (for example `app.brand.surface`).
/// - Reading tokens through [`EnvironmentValues`] (`token_colour`, `token_length`, etc.) is a
///   tracked read against both [`TokensKey`] and [`ColorSchemeKey`].
#[derive(Clone)]
pub struct Tokens {
    layer: Rc<Layer>,
}

/// Tokens are the same when they are the same layers.
impl PartialEq for Tokens {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.layer, &other.layer)
    }
}

thread_local! {
    static SHIPPED: Tokens = Tokens {
        layer: Rc::new(Layer {
            set: TokenSet::shipped(),
            below: None,
            theme: OnceCell::new(),
        }),
    };
}

impl Tokens {
    /// The shipped tokens.
    pub fn shipped() -> Self {
        SHIPPED.with(Clone::clone)
    }

    /// The token of that name that is nearest: in the replacements, and then in what they are over.
    pub fn get(&self, name: &str) -> Option<&Token> {
        self.layer
            .set
            .get(name)
            .or_else(|| self.layer.below.as_ref()?.get(name))
    }

    /// The token of that name from explicit `.tokens(...)` overrides above the shipped set, if any.
    pub(crate) fn overridden(&self, name: &str) -> Option<&Token> {
        let below = self.layer.below.as_ref()?;

        self.layer.set.get(name).or_else(|| below.overridden(name))
    }

    /// These tokens with `set` over them: each token of the set has the value it gives, and the
    /// others keep theirs.
    ///
    /// Panics with a usage error for a token of the set that is not here and whose name does not
    /// start with the part `app`, and for one that is here with a value of another kind.
    pub fn replaced_by(&self, set: &TokenSet) -> Self {
        for (name, token) in &set.tokens {
            match self.get(name) {
                Some(existing) if existing.kind() != token.kind() => throw_usage(format!(
                    "the token `{name}` is {:?} and cannot be replaced by a {:?}",
                    existing.kind(),
                    token.kind()
                )),
                Some(_) => {}
                None if name.split('.').next() == Some("app") => {}
                None => throw_usage(format!(
                    "`{name}` is not a token; a token of your own has a name that starts with `app.`"
                )),
            }
        }

        Self {
            layer: Rc::new(Layer {
                set: set.clone(),
                below: Some(self.clone()),
                theme: OnceCell::new(),
            }),
        }
    }

    /// The theme these tokens make: what colours and blurs are, unless the app sets a theme.
    pub fn theme(&self) -> Theme {
        *self.layer.theme.get_or_init(|| Theme::from_tokens(self))
    }

    /// The names of all the tokens, once each, in order.
    pub fn names(&self) -> Vec<String> {
        let mut names = std::collections::BTreeSet::new();
        let mut layer = Some(self);

        while let Some(tokens) = layer {
            names.extend(tokens.layer.set.names().map(str::to_owned));
            layer = tokens.layer.below.as_ref();
        }

        names.into_iter().collect()
    }

    fn token(&self, name: &str) -> &Token {
        self.get(name)
            .unwrap_or_else(|| throw_usage(format!("`{name}` is not in the token set")))
    }

    fn wrong_kind(name: &str, wanted: &str, found: TokenKind) -> ! {
        throw_usage(format!(
            "the token `{name}` is {found:?} and cannot be read as {wanted}"
        ))
    }

    /// A colour or a fill, as a colour with an alpha.
    pub fn colour(&self, name: &str, scheme: ColorScheme) -> Color {
        match self.token(name).value(scheme) {
            TokenValue::Colour(color) => *color,
            TokenValue::Fill(layers) => flattened(layers),
            other => Self::wrong_kind(name, "a colour", other.kind()),
        }
    }

    pub fn opacity(&self, name: &str, scheme: ColorScheme) -> f32 {
        match self.token(name).value(scheme) {
            TokenValue::Opacity(opacity) => *opacity,
            other => Self::wrong_kind(name, "an opacity", other.kind()),
        }
    }

    pub fn length(&self, name: &str, scheme: ColorScheme) -> f32 {
        match self.token(name).value(scheme) {
            TokenValue::Length(length) => *length,
            other => Self::wrong_kind(name, "a length", other.kind()),
        }
    }

    pub fn font_size(&self, name: &str, scheme: ColorScheme) -> f32 {
        match self.token(name).value(scheme) {
            TokenValue::FontSize(size) => *size,
            other => Self::wrong_kind(name, "a font size", other.kind()),
        }
    }

    pub fn font_weight(&self, name: &str, scheme: ColorScheme) -> u16 {
        match self.token(name).value(scheme) {
            TokenValue::FontWeight(weight) => *weight,
            other => Self::wrong_kind(name, "a font weight", other.kind()),
        }
    }

    pub fn shadow(&self, name: &str, scheme: ColorScheme) -> ShadowToken {
        match self.token(name).value(scheme) {
            TokenValue::Shadow(shadow) => *shadow,
            other => Self::wrong_kind(name, "a shadow", other.kind()),
        }
    }
}

/// The tokens that views below read.
pub struct TokensKey;

impl EnvironmentKey for TokensKey {
    type Value = Tokens;

    const NAME: &'static str = "elg.tokens";

    fn default_value(_: &EnvironmentValues) -> Tokens {
        Tokens::shipped()
    }
}

/// Reading tokens where views are built, for the colour scheme of the environment. These are
/// tracked reads, so a view that reads one in a reactive argument follows a change of a token and
/// of the colour scheme.
impl EnvironmentValues {
    /// The tokens here.
    pub fn tokens(&self) -> Tokens {
        self.get::<TokensKey>()
    }

    pub fn token_colour(&self, name: &str) -> Color {
        self.tokens().colour(name, self.get::<ColorSchemeKey>())
    }

    pub fn token_opacity(&self, name: &str) -> f32 {
        self.tokens().opacity(name, self.get::<ColorSchemeKey>())
    }

    pub fn token_length(&self, name: &str) -> f32 {
        self.tokens().length(name, self.get::<ColorSchemeKey>())
    }

    pub fn token_font_size(&self, name: &str) -> f32 {
        self.tokens().font_size(name, self.get::<ColorSchemeKey>())
    }

    pub fn token_font_weight(&self, name: &str) -> u16 {
        self.tokens()
            .font_weight(name, self.get::<ColorSchemeKey>())
    }

    pub fn token_shadow(&self, name: &str) -> ShadowToken {
        self.tokens().shadow(name, self.get::<ColorSchemeKey>())
    }
}

struct SharedTokensSlot {
    set: Rc<std::cell::RefCell<Prop<TokenSet>>>,
    outside: Rc<std::cell::RefCell<EnvironmentValues>>,
    environment: EnvironmentValues,
    tokens: Computed<Tokens>,
    swapped: elg_reactive::State<u64>,
}

struct Replaced {
    content: View,
    set: Prop<TokenSet>,
}

impl ViewNode for Replaced {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let mut environment = context.environment().clone();
        let set = Rc::new(std::cell::RefCell::new(self.set.clone()));
        let outside = Rc::new(std::cell::RefCell::new(context.environment().clone()));
        let swapped = elg_reactive::State::new(0_u64);

        // What the tokens are follows what is above and the set, which may follow state. It is
        // worked out when they change, and not at each read.
        let tokens = {
            let (set, outside) = (set.clone(), outside.clone());

            Computed::new(move || {
                swapped.get();

                let outside = outside.borrow();

                outside
                    .get::<TokensKey>()
                    .replaced_by(&set.borrow().get(&outside))
            })
        };

        // What is wrong with the tokens is said where the view is built, and not at the first
        // read. A set that follows state and is wrong later is said where it is read.
        untrack(|| tokens.get());

        environment.set::<TokensKey>(Prop::from_fn(move || tokens.get()));

        let id = self
            .content
            .lower(&context.with_environment(environment.clone()));
        let shared = Rc::new(SharedTokensSlot {
            set,
            outside,
            environment,
            tokens,
            swapped,
        });

        context.tree().add_component(id, shared);

        id
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> crate::view::update::UpdateOutcome {
        use crate::view::update::UpdateOutcome;

        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Replaced>()) else {
            return UpdateOutcome::Failed;
        };

        let Some(slot) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<SharedTokensSlot>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        *slot.set.borrow_mut() = self.set.clone();
        *slot.outside.borrow_mut() = context.environment().clone();
        slot.swapped.set(slot.swapped.peek() + 1);
        untrack(|| slot.tokens.get());

        let child_ctx = context.with_environment(slot.environment.clone());
        let outcome = self
            .content
            .update_outcome(&old.content, id, depth + 1, &child_ctx);

        if let UpdateOutcome::Replaced(made) = outcome {
            context.tree().add_component(made, slot);
        }

        outcome
    }
}

/// The modifier that replaces tokens.
#[crate::dot_helpers]
pub trait TokensExt: IntoView + Sized {
    /// Replaces tokens for this view and what is inside it: each token of `set` has the value it
    /// gives, the others keep theirs, and the nearest replacement applies. A token of your own has
    /// a name that starts with `app.`.
    fn tokens(self, set: impl IntoProp<TokenSet>) -> View {
        View::new(Replaced {
            content: self.into_view(),
            set: set.into_prop(),
        })
    }
}

impl<V: IntoView> TokensExt for V {}

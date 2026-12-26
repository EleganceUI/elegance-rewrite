//! The [`Svg`] vector image view and [`SvgSource`].

use crate::environment::EnvironmentValues;
use crate::environment::prop::{IntoProp, Prop};
use crate::events::contains;
use crate::graphics::paint::{DisplayList, translate};
use crate::graphics::svg::parse::SvgDocument;
use crate::layout::Layout;
use crate::layout::modifiers::ContentMode;
use crate::styles::theme::ForegroundKey;
use crate::tree::{Change, ElementId, ElementKind};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::log_warning;
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_paint::Color;
use elg_render::display::Command;
use std::path::PathBuf;
use std::sync::Arc;

/// Where an [`Svg`] view gets its vector artwork from.
#[derive(Debug, Clone)]
pub enum SvgSource {
    /// Inline SVG markup text.
    Markup(Arc<str>),
    /// Raw UTF-8 SVG bytes.
    Data(Arc<[u8]>),
    /// A file path on disk.
    File(PathBuf),
    /// A pre-parsed [`SvgDocument`].
    Document(Arc<SvgDocument>),
}

impl PartialEq for SvgSource {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Markup(a), Self::Markup(b)) => Arc::ptr_eq(a, b) || a == b,
            (Self::Data(a), Self::Data(b)) => Arc::ptr_eq(a, b) || a == b,
            (Self::File(a), Self::File(b)) => a == b,
            (Self::Document(a), Self::Document(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl From<&str> for SvgSource {
    fn from(markup: &str) -> Self {
        Self::Markup(Arc::from(markup))
    }
}

impl From<String> for SvgSource {
    fn from(markup: String) -> Self {
        Self::Markup(Arc::from(markup))
    }
}

impl From<Arc<str>> for SvgSource {
    fn from(markup: Arc<str>) -> Self {
        Self::Markup(markup)
    }
}

impl From<Arc<[u8]>> for SvgSource {
    fn from(data: Arc<[u8]>) -> Self {
        Self::Data(data)
    }
}

impl From<Vec<u8>> for SvgSource {
    fn from(data: Vec<u8>) -> Self {
        Self::Data(Arc::from(data))
    }
}

impl From<PathBuf> for SvgSource {
    fn from(path: PathBuf) -> Self {
        Self::File(path)
    }
}

impl From<&std::path::Path> for SvgSource {
    fn from(path: &std::path::Path) -> Self {
        Self::File(path.to_path_buf())
    }
}

impl From<Arc<SvgDocument>> for SvgSource {
    fn from(doc: Arc<SvgDocument>) -> Self {
        Self::Document(doc)
    }
}

impl From<SvgDocument> for SvgSource {
    fn from(doc: SvgDocument) -> Self {
        Self::Document(Arc::new(doc))
    }
}

fn load_document(source: &SvgSource) -> Option<Arc<SvgDocument>> {
    match source {
        SvgSource::Document(doc) => Some(doc.clone()),
        SvgSource::Markup(markup) => match SvgDocument::parse(markup) {
            Ok(doc) => Some(Arc::new(doc)),
            Err(error) => {
                log_warning(&format!("Svg: {error}"));
                None
            }
        },
        SvgSource::Data(bytes) => match SvgDocument::parse_bytes(bytes) {
            Ok(doc) => Some(Arc::new(doc)),
            Err(error) => {
                log_warning(&format!("Svg: {error}"));
                None
            }
        },
        SvgSource::File(path) => match std::fs::read(path) {
            Ok(bytes) => match SvgDocument::parse_bytes(&bytes) {
                Ok(doc) => Some(Arc::new(doc)),
                Err(error) => {
                    log_warning(&format!("Svg: \"{}\": {error}", path.display()));
                    None
                }
            },
            Err(_) => {
                log_warning(&format!("Svg: can't read \"{}\"", path.display()));
                None
            }
        },
    }
}

/// A vector image rendered sharply as GPU paths at any size and display scale.
///
/// By default an `Svg` sizes to its intrinsic SVG dimensions (from `width`/`height` or `viewBox`),
/// fits its artwork inside the frame preserving aspect ratio, and resolves `currentColor` from the
/// active foreground colour of the environment.
#[derive(Clone, PartialEq)]
pub struct Svg {
    source: SvgSource,
    resizable: bool,
    content_mode: Option<ContentMode>,
    tint: Option<Prop<Color>>,
}

#[crate::dot_helpers]
impl Svg {
    /// Creates a vector image from an [`SvgSource`] (markup string, bytes, file path, or parsed
    /// [`SvgDocument`]).
    pub fn new(source: impl Into<SvgSource>) -> Self {
        Self {
            source: source.into(),
            resizable: false,
            content_mode: None,
            tint: None,
        }
    }

    /// Creates a vector image from inline SVG markup.
    pub fn parse(svg: impl Into<String>) -> Self {
        Self::new(SvgSource::Markup(Arc::from(svg.into())))
    }

    /// Creates a vector image from a pre-parsed [`SvgDocument`].
    pub fn document(doc: Arc<SvgDocument>) -> Self {
        Self::new(SvgSource::Document(doc))
    }

    /// Creates a vector image from an SVG file on disk.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::new(SvgSource::File(path.into()))
    }

    /// Creates a vector image from encoded UTF-8 SVG bytes.
    pub fn data(bytes: impl Into<Arc<[u8]>>) -> Self {
        Self::new(SvgSource::Data(bytes.into()))
    }

    /// Lets the SVG scale to fill its proposed layout size instead of keeping its natural size.
    pub fn resizable(mut self) -> Self {
        self.resizable = true;

        self
    }

    /// Controls how the SVG fits within its frame (`ContentMode::Fit` or `ContentMode::Fill`).
    /// When unset, the SVG's own `preserveAspectRatio` attribute applies (default: fit).
    pub fn content_mode(mut self, mode: impl Into<ContentMode>) -> Self {
        self.content_mode = Some(mode.into());

        self
    }

    /// Overrides the colour used for `currentColor` fills and strokes inside the SVG.
    pub fn tint_color(mut self, color: impl IntoProp<Color>) -> Self {
        self.tint = Some(color.into_prop());

        self
    }
}

impl IntoView for Svg {
    fn into_view(self) -> View {
        View::new(self)
    }
}

struct CachedCommands {
    size: Size,
    scale: f32,
    current_color: Color,
    content_mode: Option<ContentMode>,
    commands: Vec<Command>,
}

struct SvgElement {
    document: Option<Arc<SvgDocument>>,
    resizable: bool,
    content_mode: Option<ContentMode>,
    current_color: Color,
    cache: Option<CachedCommands>,
}

impl SvgElement {
    fn commands_for(&mut self, frame: Rect, scale: f32) -> Vec<Command> {
        let Some(doc) = &self.document else {
            return Vec::new();
        };

        let size = frame.size();
        let hit = self.cache.as_ref().is_some_and(|c| {
            c.size == size
                && c.scale.to_bits() == scale.to_bits()
                && c.current_color == self.current_color
                && c.content_mode == self.content_mode
        });

        if !hit {
            let local = Rect::new(0.0, 0.0, size.width, size.height);
            let commands = doc.commands_in(local, self.current_color, scale, self.content_mode);
            self.cache = Some(CachedCommands {
                size,
                scale,
                current_color: self.current_color,
                content_mode: self.content_mode,
                commands,
            });
        }

        let mut commands = self
            .cache
            .as_ref()
            .expect("populated above")
            .commands
            .clone();
        translate(&mut commands, frame.x, frame.y);
        commands
    }
}

impl ElementKind for SvgElement {
    fn name(&self) -> &'static str {
        "Svg"
    }

    fn inspect(&self, out: &mut crate::accessibility::inspect::Inspection) {
        if let Some(doc) = &self.document {
            let size = doc.size();
            out.detail = format!("{:.0}x{:.0}", size.width, size.height);
        } else {
            out.detail = "invalid".to_owned();
        }
        out.swatch("currentColor", self.current_color);
    }

    fn accessibility(&self, info: &mut crate::accessibility::AccessibilityInfo) {
        info.role = crate::accessibility::AccessRole::Image;
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        let natural = self
            .document
            .as_ref()
            .map_or(Size::default(), |doc| doc.size());

        if self.resizable {
            proposal.replacing_unspecified(natural)
        } else {
            natural
        }
    }

    fn paint(&mut self, layout: &mut Layout<'_>, id: ElementId, list: &mut DisplayList) {
        let frame = layout.frame_of(id);
        if frame.is_empty() {
            return;
        }

        let commands = self.commands_for(frame, list.scale);
        list.commands.extend(commands);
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

impl Svg {
    fn color_prop(&self) -> Prop<Color> {
        let own = self.tint.clone();
        Prop::from_environment(move |environment: &EnvironmentValues| match &own {
            Some(color) => color.get(environment),
            None => environment.get::<ForegroundKey>(),
        })
    }
}

impl ViewNode for Svg {
    fn same_as(&self, other: &dyn ViewNode) -> bool {
        other
            .as_any()
            .and_then(|other| other.downcast_ref::<Svg>())
            .is_some_and(|other| self == other)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let document = load_document(&self.source);
        let id = context.tree().insert(SvgElement {
            document,
            resizable: self.resizable,
            content_mode: self.content_mode,
            current_color: Color::BLACK,
            cache: None,
        });

        context.bind_as(
            id,
            "current_color",
            self.color_prop(),
            |element: &mut SvgElement, color| {
                if element.current_color == color {
                    Change::None
                } else {
                    element.current_color = color;
                    element.cache = None;

                    Change::Paint
                }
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
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Svg>()) else {
            return false;
        };

        let source_changed = self.source != old.source;
        let next_doc = source_changed.then(|| load_document(&self.source));
        let resizable = self.resizable;
        let content_mode = self.content_mode;

        let updated = context
            .tree()
            .update_kind::<SvgElement>(id, |element| {
                let layout_changed = element.resizable != resizable || next_doc.is_some();
                let paint_changed = element.content_mode != content_mode || layout_changed;

                element.resizable = resizable;
                element.content_mode = content_mode;
                if let Some(doc) = next_doc {
                    element.document = doc;
                }
                if paint_changed {
                    element.cache = None;
                }

                if layout_changed {
                    Change::Layout
                } else if paint_changed {
                    Change::Paint
                } else {
                    Change::None
                }
            })
            .is_some();

        if !updated {
            return false;
        }

        if self.tint != old.tint {
            return context.rebind::<SvgElement, Color>(id, "current_color", self.color_prop());
        }

        true
    }
}

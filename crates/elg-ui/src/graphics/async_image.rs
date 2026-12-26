//! A picture that is fetched from a URL: a view of the phase it is in, loading, shown or failed.

use crate::controls::progress::Progress;
use crate::floating::tooltip::TooltipExt;
use crate::graphics::image::{Image, ImageInterpolation, ImageRenderingMode};
use crate::graphics::raster::{ImageLimits, probe_image};
use crate::layout::modifiers::ContentMode;
use crate::styles::theme::ThemeColor;
use crate::text::font::FontExt;
use crate::tree::ElementId;
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_core::log_warning;
use elg_core::ui_tasks::post_ui_task;
use elg_net::{FetchOptions, FetchTask, HttpCache, Response, fetch};
use elg_paint::UnitPoint;
use elg_reactive::State;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// How far an `AsyncImage` has got.
pub enum AsyncImagePhase {
    Loading,
    /// The picture, which is made to be shown: it can be made resizable.
    Success(Image),
    /// Why not.
    Failure(String),
}

/// How an `AsyncImage` is made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AsyncImageOptions {
    /// How many pixels of the picture make a point.
    pub scale: f32,
    /// With the default content: the picture takes the room it is given, keeping its shape this way.
    pub content_mode: Option<ContentMode>,
    /// Focal alignment point (`object-position`) used with `content_mode`; defaults to centre.
    pub content_position: UnitPoint,
    /// How texels are sampled when scaled.
    pub interpolation: ImageInterpolation,
    /// Whether the picture is drawn with its original colours or as a monochrome template.
    pub rendering_mode: ImageRenderingMode,
    /// Whether an animated image plays automatically.
    pub playing: bool,
    pub max_pixels: u64,
    pub max_side: u32,
    /// Whether what is fetched is kept on disk, where the image cache has a place for it.
    pub disk_cache: bool,
}

impl Default for AsyncImageOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            content_mode: None,
            content_position: UnitPoint::CENTER,
            interpolation: ImageInterpolation::Linear,
            rendering_mode: ImageRenderingMode::Original,
            playing: true,
            max_pixels: ImageLimits::DEFAULT_MAX_PIXELS,
            max_side: ImageLimits::DEFAULT_MAX_SIDE,
            disk_cache: true,
        }
    }
}

/// What was fetched, kept for as long as there is room: 64 MiB, the oldest first out.
const BUDGET: usize = 64 << 20;

#[derive(Default)]
struct Downloads {
    order: VecDeque<String>,
    pictures: HashMap<String, Arc<[u8]>>,
    bytes: usize,
    /// Counts the times the cache was cleared, so that what was on its way then is not kept.
    generation: u64,
}

thread_local! {
    static DOWNLOADS: RefCell<Downloads> = RefCell::new(Downloads::default());
    static LOADERS: RefCell<HashMap<u64, Weak<Loader>>> = RefCell::new(HashMap::new());
}

static NEXT_LOADER: AtomicU64 = AtomicU64::new(1);

/// Where fetched pictures are kept on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageCacheOptions {
    /// Whether they are kept on disk.
    pub disk: bool,
    /// How much of the disk they may take: the files that were used longest ago go first.
    pub disk_limit: u64,
    /// Where; none is `<user cache folder>/elegance/<the app>/images`.
    pub directory: Option<std::path::PathBuf>,
}

impl Default for ImageCacheOptions {
    fn default() -> Self {
        Self {
            disk: true,
            disk_limit: 256 << 20,
            directory: None,
        }
    }
}

#[derive(Default)]
struct Disk {
    options: ImageCacheOptions,
    cache: Option<Arc<HttpCache>>,
}

thread_local! {
    static DISK: RefCell<Disk> = RefCell::new(Disk::default());
}

/// The cache on disk, made when it is first wanted: none when the options or the environment
/// (`ELG_IMAGE_CACHE=off`) say so, or when the system has no place for it.
fn disk_cache() -> Option<Arc<HttpCache>> {
    DISK.with(|disk| {
        let mut disk = disk.borrow_mut();

        if !disk.options.disk || std::env::var("ELG_IMAGE_CACHE").is_ok_and(|value| value == "off")
        {
            return None;
        }

        if disk.cache.is_none() {
            let directory = disk.options.directory.clone().or_else(|| {
                let app = std::env::current_exe()
                    .ok()
                    .and_then(|path| {
                        path.file_stem()
                            .map(|stem| stem.to_string_lossy().into_owned())
                    })
                    .unwrap_or_else(|| "app".to_owned());

                HttpCache::default_directory(&app)
            })?;

            disk.cache = Some(Arc::new(HttpCache::new(directory, disk.options.disk_limit)));
        }

        disk.cache.clone()
    })
}

/// Changes where fetched pictures are kept on disk. What the old cache had is left where it is, and
/// nothing more is stored in it.
pub fn set_image_cache(options: ImageCacheOptions) {
    DISK.with(|disk| {
        let mut disk = disk.borrow_mut();

        if let Some(old) = disk.cache.take() {
            old.retire();
        }

        disk.options = options;
    });
}

/// Forgets what was fetched, in memory and on disk.
pub fn clear_image_cache() {
    if let Some(cache) = disk_cache() {
        cache.clear();
    }

    DOWNLOADS.with(|downloads| {
        let mut downloads = downloads.borrow_mut();
        let generation = downloads.generation + 1;

        *downloads = Downloads {
            generation,
            ..Downloads::default()
        };
    });
}

fn find_download(url: &str) -> Option<Arc<[u8]>> {
    DOWNLOADS.with(|downloads| downloads.borrow().pictures.get(url).cloned())
}

fn store_download(url: &str, data: Arc<[u8]>) {
    DOWNLOADS.with(|downloads| {
        let mut downloads = downloads.borrow_mut();

        if downloads.pictures.contains_key(url) {
            return;
        }

        downloads.bytes += data.len();
        downloads.order.push_back(url.to_owned());
        downloads.pictures.insert(url.to_owned(), data);

        while downloads.bytes > BUDGET && downloads.order.len() > 1 {
            if let Some(oldest) = downloads.order.pop_front()
                && let Some(gone) = downloads.pictures.remove(&oldest)
            {
                downloads.bytes -= gone.len();
            }
        }
    });
}

/// 0 while it loads, 1 once it shows, 2 when it failed.
struct Loader {
    id: Cell<Option<u64>>,
    url: RefCell<String>,
    limits: Cell<ImageLimits>,
    scale: Cell<f32>,
    interpolation: Cell<ImageInterpolation>,
    rendering_mode: Cell<ImageRenderingMode>,
    playing: Cell<bool>,
    disk_cache: Cell<bool>,
    generation: Cell<u64>,
    content: RefCell<Rc<dyn Fn(AsyncImagePhase) -> View>>,
    phase: State<i32>,
    version: State<u64>,
    bytes: RefCell<Option<Arc<[u8]>>>,
    error: RefCell<String>,
    task: RefCell<Option<FetchTask>>,
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Loader {
    fn cancel(&self) {
        if let Some(id) = self.id.take() {
            let _ = LOADERS.try_with(|loaders| {
                loaders.borrow_mut().remove(&id);
            });
        }

        if let Some(task) = self.task.borrow_mut().take() {
            task.cancel();
        }
    }

    fn reload(self: &Rc<Self>, url: String, limits: ImageLimits, disk_cache: bool) {
        self.cancel();
        *self.url.borrow_mut() = url;
        self.limits.set(limits);
        self.disk_cache.set(disk_cache);
        self.generation
            .set(DOWNLOADS.with(|downloads| downloads.borrow().generation));
        self.start();
    }

    fn start(self: &Rc<Self>) {
        let url = self.url.borrow().clone();

        if let Some(cached) = find_download(&url) {
            // Probed again, with the limits of this view.
            self.show(cached);

            return;
        }

        let id = NEXT_LOADER.fetch_add(1, Ordering::Relaxed);

        self.id.set(Some(id));
        LOADERS.with(|loaders| loaders.borrow_mut().insert(id, Rc::downgrade(self)));

        let options = FetchOptions {
            cache: self.disk_cache.get().then(disk_cache).flatten(),
            ..FetchOptions::default()
        };
        let task = fetch(&url, options, move |result| {
            post_ui_task(move || {
                let loader = LOADERS
                    .with(|loaders| loaders.borrow_mut().remove(&id))
                    .and_then(|weak| weak.upgrade());

                if let Some(loader) = loader {
                    loader.id.set(None);
                    loader.finish(result);
                }
            });
        });

        *self.task.borrow_mut() = Some(task);
    }

    fn finish(self: &Rc<Self>, result: Result<Response, elg_core::Error>) {
        match result {
            Err(error) => self.fail(&error.to_string()),
            Ok(response) => {
                let data: Arc<[u8]> = Arc::from(response.body);

                if self.show(data.clone())
                    && self.generation.get()
                        == DOWNLOADS.with(|downloads| downloads.borrow().generation)
                {
                    let url = self.url.borrow().clone();

                    store_download(&url, data);
                }
            }
        }
    }

    /// What was fetched must be a picture: an error page is not.
    fn show(&self, data: Arc<[u8]>) -> bool {
        let limits = self.limits.get();

        if let Err(error) = probe_image(&data, &limits) {
            self.fail(&error.to_string());

            return false;
        }

        *self.bytes.borrow_mut() = Some(data);
        self.phase.set(1);
        self.version.set(self.version.peek() + 1);

        true
    }

    fn fail(&self, why: &str) {
        log_warning(&format!("AsyncImage: {}: {why}", self.url.borrow()));

        *self.error.borrow_mut() = why.to_owned();
        self.phase.set(2);
        self.version.set(self.version.peek() + 1);
    }

    fn phase_view(&self) -> View {
        let content = self.content.borrow().clone();

        match self.phase.get() {
            0 => content(AsyncImagePhase::Loading),
            1 => match self.bytes.borrow().clone() {
                Some(bytes) => {
                    let limits = self.limits.get();

                    content(AsyncImagePhase::Success(
                        Image::data(bytes)
                            .scale(self.scale.get())
                            .interpolation(self.interpolation.get())
                            .rendering_mode(self.rendering_mode.get())
                            .playing(self.playing.get())
                            .max_pixels(limits.max_pixels)
                            .max_side(limits.max_side),
                    ))
                }
                None => View::empty(),
            },
            _ => content(AsyncImagePhase::Failure(self.error.borrow().clone())),
        }
    }
}

struct AsyncImageNode {
    url: String,
    content: Rc<dyn Fn(AsyncImagePhase) -> View>,
    options: AsyncImageOptions,
}

impl ViewNode for AsyncImageNode {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let limits = ImageLimits::new(self.options.max_pixels, self.options.max_side);
        let loader = Rc::new(Loader {
            id: Cell::new(None),
            url: RefCell::new(self.url.clone()),
            limits: Cell::new(limits),
            scale: Cell::new(self.options.scale),
            interpolation: Cell::new(self.options.interpolation),
            rendering_mode: Cell::new(self.options.rendering_mode),
            playing: Cell::new(self.options.playing),
            disk_cache: Cell::new(self.options.disk_cache),
            generation: Cell::new(DOWNLOADS.with(|downloads| downloads.borrow().generation)),
            content: RefCell::new(self.content.clone()),
            phase: State::new(0),
            version: State::new(0),
            bytes: RefCell::new(None),
            error: RefCell::new(String::new()),
            task: RefCell::new(None),
        });

        let initial_loading = (self.content)(AsyncImagePhase::Loading);

        loader.start();

        let initial = if loader.phase.peek() == 0 {
            initial_loading
        } else {
            elg_reactive::untrack(|| loader.phase_view())
        };
        let slot = crate::view::update::ViewSlot::new(initial);
        let slot_view = slot.view();
        let id = slot_view.lower(context);

        context
            .tree()
            .keep_binding(id, "async_loader", loader.clone());

        let started = Cell::new(false);

        elg_reactive::effect(move || {
            let _ = loader.phase.get();
            let _ = loader.version.get();

            if !started.replace(true) {
                return;
            }

            let next = elg_reactive::untrack(|| loader.phase_view());

            elg_reactive::untrack(|| slot.update(&next));
        });

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<AsyncImageNode>())
        else {
            return false;
        };

        let Some(loader) = context
            .tree()
            .binding(id, "async_loader")
            .and_then(|loader| loader.downcast::<Loader>().ok())
        else {
            return false;
        };

        let limits = ImageLimits::new(self.options.max_pixels, self.options.max_side);
        let old_limits = ImageLimits::new(old.options.max_pixels, old.options.max_side);
        let refetch = self.url != old.url
            || limits != old_limits
            || self.options.disk_cache != old.options.disk_cache;

        *loader.content.borrow_mut() = self.content.clone();
        loader.scale.set(self.options.scale);
        loader.interpolation.set(self.options.interpolation);
        loader.rendering_mode.set(self.options.rendering_mode);
        loader.playing.set(self.options.playing);

        if refetch {
            // Keep the previously loaded image visible until the new fetch finishes or fails.
            loader.reload(self.url.clone(), limits, self.options.disk_cache);
        } else if self.options.scale.to_bits() != old.options.scale.to_bits()
            || self.options.interpolation != old.options.interpolation
            || self.options.rendering_mode != old.options.rendering_mode
            || self.options.playing != old.options.playing
            || self.options.content_mode != old.options.content_mode
            || self.options.content_position.x.to_bits() != old.options.content_position.x.to_bits()
            || self.options.content_position.y.to_bits() != old.options.content_position.y.to_bits()
            || !Rc::ptr_eq(&self.content, &old.content)
        {
            loader.version.set(loader.version.peek() + 1);
        }

        true
    }
}

/// A picture fetched from `url`, with `content` making the view for each phase: loading, shown with
/// the picture, or failed with why. Making the view fetches nothing; mounting it does. What was
/// fetched is kept, up to 64 MiB, and views of the same URL share it.
pub fn async_image_with(
    url: impl Into<String>,
    options: AsyncImageOptions,
    content: impl Fn(AsyncImagePhase) -> View + 'static,
) -> View {
    View::new(AsyncImageNode {
        url: url.into(),
        content: Rc::new(content),
        options,
    })
}

/// A picture fetched from `url`: busy while it loads, the picture when it is there, and a broken
/// picture with the reason as its tooltip when it is not.
pub fn async_image(url: impl Into<String>, options: AsyncImageOptions) -> View {
    let mode = options.content_mode;
    let position = options.content_position;

    async_image_with(url, options, move |phase| match phase {
        AsyncImagePhase::Loading => Progress::indeterminate().into_view(),
        AsyncImagePhase::Failure(error) => Image::system("image-broken")
            .into_view()
            .foreground_style(ThemeColor::Tertiary)
            .tooltip(error),
        AsyncImagePhase::Success(image) => match mode {
            Some(mode) => image
                .content_mode_with(mode, |o| o.anchor(position))
                .into_view(),
            None => image.into_view(),
        },
    })
}

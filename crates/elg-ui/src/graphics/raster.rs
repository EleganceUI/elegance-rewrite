//! Raster images from files and data: what is known of one without decoding it, decoding within
//! limits, and the assets that views share while they are on screen.

use elg_core::log_warning;
use elg_reactive::{State, without_scope};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

pub use elg_media::{
    DecodedFrame, DecodedImage, ImageInfo, ImageLimits, ImageLoopCount, ImageSource, decode_image,
    decode_image_frames, max_texture_side, probe_image, set_max_texture_side,
};

/// An image that views show, shared by the views of the same source. UI thread only.
pub(crate) struct ImageAsset {
    pub info: ImageInfo,
    pub failed: bool,
    /// The decoded pixels or animation frames, once decoded.
    pub decoded: State<Option<Arc<DecodedImage>>>,
}

/// The pixels belong to no view: the views that show the asset come and go, and the first to make
/// it must not take them with it when it ends.
impl Drop for ImageAsset {
    fn drop(&mut self) {
        self.decoded.dispose();
    }
}

thread_local! {
    /// The assets that are alive, by what they are made from.
    static ASSETS: RefCell<HashMap<String, Weak<ImageAsset>>> = RefCell::new(HashMap::new());
    /// The assets by number, which what the decoder hands back is told by.
    static BY_ID: RefCell<HashMap<u64, Weak<ImageAsset>>> = RefCell::new(HashMap::new());
}

static NEXT_ASSET: AtomicU32 = AtomicU32::new(1);

type Job = Box<dyn FnOnce() + Send>;

/// A few threads decode, so that the UI thread never does. None where no thread can be started, as
/// on the web, and then the UI thread decodes, which is slow but shows the image.
fn decoder_threads() -> &'static Option<Mutex<Sender<Job>>> {
    static QUEUE: OnceLock<Option<Mutex<Sender<Job>>>> = OnceLock::new();

    QUEUE.get_or_init(|| {
        let (sender, receiver) = channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        let mut running = 0;
        let count = (std::thread::available_parallelism().map_or(1, usize::from) / 4).clamp(1, 3);

        for index in 0..count {
            let receiver = receiver.clone();

            let started = std::thread::Builder::new()
                .name(format!("elg-image-decoder-{index}"))
                .spawn(move || {
                    loop {
                        let job = receiver.lock().ok().and_then(|queue| queue.recv().ok());

                        match job {
                            Some(job) => job(),
                            None => break,
                        }
                    }
                });

            running += usize::from(started.is_ok());
        }

        (running > 0).then(|| Mutex::new(sender))
    })
}

/// A number that tells the same bytes from others: FNV-1a, and the length.
fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hash = 14_695_981_039_346_656_037_u64;

    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }

    hash ^ bytes.len() as u64
}

/// The asset for a source: the one that is alive for the same, or a new one, whose pixels are
/// decoded in the background. A file that can't be read or is not an image gives an asset that
/// failed, and a warning in the log; it is not shared.
pub(crate) fn load_asset(source: &ImageSource, limits: ImageLimits) -> Rc<ImageAsset> {
    let (key, name) = match source {
        ImageSource::Data(data) => (
            format!(
                "{}x{}:data:{:016x}",
                limits.max_pixels,
                limits.max_side,
                fingerprint(data)
            ),
            "image data".to_owned(),
        ),
        ImageSource::File(path) => {
            let absolute = std::path::absolute(path).unwrap_or_else(|_| path.clone());
            let stamp = std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |time| time.as_nanos());

            (
                format!(
                    "{}x{}:file:{}:{stamp}",
                    limits.max_pixels,
                    limits.max_side,
                    absolute.display()
                ),
                file_name(path),
            )
        }
    };

    if let Some(alive) = ASSETS.with(|assets| assets.borrow().get(&key).and_then(Weak::upgrade)) {
        return alive;
    }

    ASSETS.with(|assets| {
        assets
            .borrow_mut()
            .retain(|_, asset| asset.strong_count() > 0)
    });
    BY_ID.with(|assets| {
        assets
            .borrow_mut()
            .retain(|_, asset| asset.strong_count() > 0)
    });

    let failed = || {
        Rc::new(ImageAsset {
            info: ImageInfo {
                width: 0,
                height: 0,
            },
            failed: true,
            decoded: without_scope(|| State::new(None)),
        })
    };
    let bytes: Arc<[u8]> = match source {
        ImageSource::Data(data) => data.clone(),
        ImageSource::File(path) => match std::fs::read(path) {
            Ok(bytes) => Arc::from(bytes),
            Err(_) => {
                log_warning(&format!("Image: can't read \"{}\"", path.display()));

                return failed();
            }
        },
    };
    let info = match probe_image(&bytes, &limits) {
        Ok(info) => info,
        Err(error) => {
            log_warning(&format!("Image: {name}: {error}"));

            return failed();
        }
    };
    let id = u64::from(NEXT_ASSET.fetch_add(1, Ordering::Relaxed));
    let asset = Rc::new(ImageAsset {
        info,
        failed: false,
        decoded: without_scope(|| State::new(None)),
    });

    ASSETS.with(|assets| assets.borrow_mut().insert(key, Rc::downgrade(&asset)));
    BY_ID.with(|assets| assets.borrow_mut().insert(id, Rc::downgrade(&asset)));

    let job: Job = Box::new(move || {
        match decode_image_frames(&bytes, &limits) {
            Ok(decoded) => {
                let decoded = Arc::new(decoded);
                elg_core::ui_tasks::post_to_ui_thread(move || {
                    // Nobody that shows it any more: nothing to give.
                    let alive =
                        BY_ID.with(|assets| assets.borrow().get(&id).and_then(Weak::upgrade));

                    if let Some(asset) = alive {
                        asset.decoded.set(Some(decoded));
                    }
                });
            }
            Err(error) => log_warning(&format!("Image: {name}: {error}")),
        }
    });

    match decoder_threads() {
        Some(queue) => {
            if let Ok(sender) = queue.lock() {
                let _ = sender.send(job);
            }
        }
        None => job(),
    }

    asset
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

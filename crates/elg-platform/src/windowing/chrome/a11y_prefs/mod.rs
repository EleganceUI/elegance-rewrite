//! System accessibility preferences (reduced motion and dynamic text scale) probed inside
//! `elg-platform` for desktop targets.

use crate::probe::a11y::clamp_system_text_scale;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

static REDUCED_MOTION: AtomicBool = AtomicBool::new(false);
static TEXT_SCALE_BITS: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

type ReducedCallback = Box<dyn Fn(bool) + Send + Sync + 'static>;
type ScaleCallback = Box<dyn Fn(f32) + Send + Sync + 'static>;

struct Listeners {
    on_reduced: Option<ReducedCallback>,
    on_scale: Option<ScaleCallback>,
}

static LISTENERS: OnceLock<Mutex<Listeners>> = OnceLock::new();

/// Whether the operating system currently prefers reduced motion.
pub(in crate::windowing) fn reduced_motion() -> bool {
    REDUCED_MOTION.load(Ordering::Relaxed)
}

/// The operating system's current accessibility text scale factor (`1.0..=2.25`).
pub(in crate::windowing) fn text_scale() -> f32 {
    clamp_system_text_scale(f32::from_bits(TEXT_SCALE_BITS.load(Ordering::Relaxed)))
}

fn set_reduced_motion(reduced: bool) -> bool {
    REDUCED_MOTION.swap(reduced, Ordering::Relaxed) != reduced
}

fn set_text_scale(scale: f32) -> bool {
    let clamped = clamp_system_text_scale(scale);
    let bits = clamped.to_bits();

    TEXT_SCALE_BITS.swap(bits, Ordering::Relaxed) != bits
}

fn notify_reduced_motion(reduced: bool) {
    if let Some(slot) = LISTENERS.get()
        && let Ok(guard) = slot.lock()
        && let Some(callback) = guard.on_reduced.as_ref()
    {
        callback(reduced);
    }
}

fn notify_text_scale(scale: f32) {
    if let Some(slot) = LISTENERS.get()
        && let Ok(guard) = slot.lock()
        && let Some(callback) = guard.on_scale.as_ref()
    {
        callback(scale);
    }
}

/// Probes the initial system reduced-motion and text-scale preferences and starts listening for
/// live changes where the operating system provides notifications.
pub(in crate::windowing) fn follow(
    on_reduced: impl Fn(bool) + Send + Sync + 'static,
    on_scale: impl Fn(f32) + Send + Sync + 'static,
) {
    let slot = LISTENERS.get_or_init(|| {
        Mutex::new(Listeners {
            on_reduced: None,
            on_scale: None,
        })
    });

    if let Ok(mut guard) = slot.lock() {
        guard.on_reduced = Some(Box::new(on_reduced));
        guard.on_scale = Some(Box::new(on_scale));
    }

    #[cfg(windows)]
    windows::init();

    #[cfg(target_os = "macos")]
    macos::init();

    #[cfg(target_os = "linux")]
    linux::follow();
}

/// Re-reads fast synchronous OS preferences (such as Windows SPI and registry values) and emits
/// change notifications if either value changed while the window was unfocused.
pub(in crate::windowing) fn refresh() {
    #[cfg(windows)]
    windows::refresh();

    #[cfg(target_os = "macos")]
    macos::refresh();
}

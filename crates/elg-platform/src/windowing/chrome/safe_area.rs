//! Window safe-area insets for desktop targets.
//!
//! On macOS 12+, `NSView.safeAreaInsets` reports insets for full-size content view title bars and
//! fullscreen camera housings (notches). Other desktop systems default to zero.

use elg_geometry::SafeAreaInsets;

/// Reads the current physical safe-area insets (in logical points) of `window`.
pub(in crate::windowing) fn insets_of(window: &winit::window::Window) -> SafeAreaInsets {
    imp::insets_of(window)
}

#[cfg(target_os = "macos")]
mod imp {
    use elg_geometry::SafeAreaInsets;
    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2::{Encode, Encoding, MainThreadMarker, msg_send, sel};
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NsEdgeInsets {
        top: f64,
        left: f64,
        bottom: f64,
        right: f64,
    }

    // SAFETY: `NSEdgeInsets` on 64-bit macOS is `{NSEdgeInsets=dddd}`.
    unsafe impl Encode for NsEdgeInsets {
        const ENCODING: Encoding = Encoding::Struct(
            "NSEdgeInsets",
            &[f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING],
        );
    }

    pub(super) fn insets_of(window: &winit::window::Window) -> SafeAreaInsets {
        if MainThreadMarker::new().is_none() {
            return SafeAreaInsets::ZERO;
        }

        let Ok(handle) = window.window_handle() else {
            return SafeAreaInsets::ZERO;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return SafeAreaInsets::ZERO;
        };

        // SAFETY: `handle.ns_view` is owned by `window` on the main thread. We check
        // `respondsToSelector:` before invoking `safeAreaInsets` (available on macOS 12+).
        unsafe {
            let Some(view): Option<Retained<NSView>> =
                Retained::retain(handle.ns_view.as_ptr().cast())
            else {
                return SafeAreaInsets::ZERO;
            };
            let responds: Bool = msg_send![&view, respondsToSelector: sel!(safeAreaInsets)];
            if !responds.as_bool() {
                return SafeAreaInsets::ZERO;
            }

            let raw: NsEdgeInsets = msg_send![&view, safeAreaInsets];

            SafeAreaInsets::new(
                raw.top as f32,
                raw.left as f32,
                raw.bottom as f32,
                raw.right as f32,
            )
            .sanitized()
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use elg_geometry::SafeAreaInsets;

    pub(super) fn insets_of(_window: &winit::window::Window) -> SafeAreaInsets {
        SafeAreaInsets::ZERO
    }
}

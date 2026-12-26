//! What the rest of Elegance needs of the system: its windows (how to ask for one, what happens to
//! it, and how to wait for that), its desktop services, and its media.
//!
//! The interface is at the root of this crate (defined in `api`), and [`desktop`] has the desktop
//! services that apps call. What talks to a system is behind the `system` feature, so that the
//! layers that only need the interface do not build it:
//!
//! - `windowing`: the windows, input, clipboard and the tree for screen readers, with winit.
//! - `desktop::native`: dialogs, notifications, badge and progress, and the tray icon.
//! - `media`: cameras and video.

mod api;
pub mod desktop;
pub mod gpu_image;
#[cfg(feature = "system")]
pub mod media;
mod probe;
mod system;
pub mod web;
#[cfg(all(feature = "system", windows))]
pub(crate) mod win32_util;
#[cfg(feature = "system")]
pub mod windowing;

pub use api::controls;
pub(crate) use api::translate;
pub use api::{
    AccessNode, AccessRole, AccessSnapshot, AccessibilityAction, AccessibilityActionKind,
    AccessibilityInfo, Clipboard, ClipboardImage, Cursor, DropEvent, Event, GesturePhase, Handles,
    Host, HostStep, InputEvent, Key, MAX_CLIPBOARD_IMAGE_BYTES, MenuEntry, MenuShortcut, Modifiers,
    MonitorInfo, NextTurn, Platform, PointerButton, PointerSource, PopupSpec, QuitQuery,
    RESIZE_MARGIN, ResizeEdge, SystemLoop, SystemMenuRole, TitleBar, ToggleState, Waker, Window,
    WindowDesc, WindowId, WindowMaterial, app_item_title, apple_keys, primary_modifier,
    resize_edge_at, word_modifier,
};
pub use elg_geometry::SafeAreaInsets;
pub use probe::{
    AccentAnswer, MAX_SYSTEM_TEXT_SCALE, MIN_SYSTEM_TEXT_SCALE, ProcessUsage,
    clamp_system_text_scale, emoji_font_candidates, fallback_font_candidates, process_usage,
    request_system_accent_color, system_font_candidates, system_font_file, warn_no_system_font,
};
pub use system::{
    system_desktop, system_desktop_backend, system_has_display, system_media_backend,
    system_platform,
};

//! What an app imports: `use eleganceui::prelude::*;`.

pub use crate::app::{
    App, AppHandle, AppKey, CloseAnswer, CloseRequest, MonitorInfo, WindowDesc, WindowHandle,
};
pub use crate::asset;
// The elements as functions, for where one is an argument: they shadow the types of the same names
// that the glob below brings in, in the namespace of values only.
pub use crate::constructors::{
    Canvas, Capsule, Circle, CustomShape, EmptyView, If, Image, Label, PathShape, Rectangle,
    RoundedRectangle, Separator, Spacer, Submenu, Svg, Text,
};
// The types of those that are made by a call of the DSL, which it names as `Name::elg_new`: a type and a
// function of one name are in different namespaces.
pub use crate::controls::{Canvas, EmptyView};
pub use crate::images::IntoImage;
pub use crate::layout::Cached;
pub use crate::shapes::{CustomShape, IntoRadii, PathShape, RoundedRectangle};
// `NavigationSplitView { .. }` of the DSL is made by the facade's builder; the view's own type is not named.
pub use crate::{DotValues, IntoProp, IntoView, Prop, View, component, elg, elg_builder};
pub use elg_app::{ViewContent, request_attention, system_accent_color};
// What a window description takes, which an app names to ask for a frame or a material.
pub use elg_app::{TitleBar, WindowMaterial};
// The thread of the UI and the version of the library.
pub use crate::version;
pub use elg_core::post_to_ui_thread;
// The errors of a run, which `main` returns and the handler of an app is given.
pub use elg_app::AppError;
pub use elg_core::{AppCode, Error, ErrorAction, ErrorKind};
// The system's dialogs for files, notifications, and the badge and progress on the icon.
pub use elg_platform::desktop::{
    ChooseFolderOptions, FileFilter, Notification, OpenFilesOptions, ProgressState,
    SaveFileOptions, TrayIcon, TrayIconOptions, TrayMenuItem, choose_files, choose_folders,
    choose_save_file, notify, open_path, open_url, reveal_in_file_manager, set_badge, set_progress,
};
// Sound, microphones, cameras and feeds of frames. What `elg-platform` implements
// (`MediaBackend` and its parts) is not for apps, and is not here.
pub use elg_media::{
    AudioDevice, AudioPlayer, AudioRecorder, AudioRecorderOptions, AudioStream, AudioStreamOptions,
    Camera, CameraDevice, CameraOptions, FeedSender, GpuImage, GpuImageError, GpuImageFormat,
    GpuImageFrame, GpuImageOrigin, GpuImageRelease, GpuImageSender, NativeFrame, PixelFormat,
    PlayOptions, ReleaseFn, ReleaseStatus, Sound, StreamWriter, VideoFeed, VideoPlayer,
    audio_input_devices, audio_output_devices, camera_devices, encode_wav,
};
// The whole of the layers an app builds views with: their names do not clash, and where they
// would the one of the UI layer is the one meant.
pub use elg_animation::*;
pub use elg_geometry::*;
pub use elg_paint::*;
pub use elg_platform::{GesturePhase, Key, Modifiers, PointerButton, PointerSource};
pub use elg_reactive::*;
pub use elg_ui::*;

/// The extension traits whose methods are the modifiers of views.
pub use crate::__private::traits::*;

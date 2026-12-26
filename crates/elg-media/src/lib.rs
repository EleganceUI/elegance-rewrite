//! Media: sound, and the frames of video that are pushed to a view.
//!
//! Sounds are played by one mixer that the system's default output is given, files are decoded as
//! WAV, FLAC and MP3 by Symphonia, and the devices are reached through CPAL. What a view shows of
//! a player (its position, its state) or of a recorder (its level, its length) is reactive state
//! of the UI thread, which the threads that work on audio update through [`Remote`].

mod audio;
mod backend;
mod camera;
mod camera_format;
mod convert;
mod decode;
mod devices;
mod feed;
mod gpu_image;
mod mixer;
mod raster;
mod recorder;
mod remote;
mod stream;
mod video_player;
mod wav;

pub use audio::{AudioPlayer, PlayOptions, Sound};
pub use backend::{
    CameraDevice, CameraEngine, CameraRequest, EngineHost, MediaBackend, VideoEngine,
    camera_devices, media_backend, set_media_backend,
};
pub use camera::{Camera, CameraOptions};
pub use camera_format::{CameraFormat, CameraMode, FrameSizes, choose_mode, pack_frame};
pub use convert::{decode_jpeg, encode_png, frame_to_bgra};
pub use devices::{AudioDevice, audio_input_devices, audio_output_devices};
pub use elg_render::display::{
    GpuImageError, GpuImageFormat, GpuImageOrigin, GpuImageRelease, NativeFrame, PixelFormat,
    ReleaseFn, ReleaseStatus,
};
pub use feed::{FeedSender, VideoFeed};
pub use gpu_image::{GpuImage, GpuImageFrame, GpuImageSender};
pub use raster::{
    DecodedFrame, DecodedImage, ImageInfo, ImageLimits, ImageLoopCount, ImageSource, decode_image,
    decode_image_frames, max_texture_side, probe_image, set_max_texture_side,
};
pub use recorder::{AudioRecorder, AudioRecorderOptions, SamplesFn};
pub use remote::{Remote, RemoteSetter};
pub use stream::{AudioStream, AudioStreamOptions, RenderFn, StreamWriter};
pub use video_player::VideoPlayer;
pub use wav::encode_wav;

/// Tests that wait for what other threads post to the UI thread take this: the queue of UI tasks
/// is shared by the whole process, so two of them would take each other's tasks.
#[cfg(test)]
pub(crate) static UI_TASKS: std::sync::Mutex<()> = std::sync::Mutex::new(());

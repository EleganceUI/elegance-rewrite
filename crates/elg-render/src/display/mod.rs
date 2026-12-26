//! The drawing commands that describe a frame.

mod command;
mod damage;
mod external;
mod items;
mod scrolls;
mod text_decoration;
mod text_run;
mod video;

pub use command::{
    BoxShadowCommand, Clip, Command, ContentMode, FrameSource, GlyphRun, Image, ImageCommand,
    ImageInterpolation, InnerShadowCommand, Layer, PathCommand, PlacedGlyph, RectCommand, Scene,
    Scroll, VideoCommand, any_command, visit_commands,
};
pub(crate) use damage::damage_from_flat;
pub use damage::{Damage, PixelRect, damage, damage_in, damage_with};
pub use external::{
    ArmedFrame, ExternalFrame, ExternalImporter, GpuImageError, GpuImageFormat, GpuImageOrigin,
    GpuImageRelease, ImportRequest, NativeFrame, ReleaseDelivery, ReleaseFn, ReleaseStatus,
    importer, set_importer,
};
pub(crate) use items::FlatScene;
pub use items::{Header, Item, Reader, items};
pub use scrolls::{
    ScrollChanges, content_bounds, duplicate_scroll_ids, scroll_changes, scroll_changes_with,
};
pub use text_decoration::{RunLook, TextLook, run_backgrounds, run_lines};
pub use video::{
    FrameData, FrameSlot, PixelFormat, VideoFrame, VideoFrames, YuvCoefficients, YuvMatrix,
    next_source_id, sources_of,
};

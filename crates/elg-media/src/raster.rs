//! Raster images: what is known of one without decoding it, decoding within limits, and where an
//! image comes from.

use elg_core::Error;
use elg_render::display::Image as Pixels;
use image::metadata::Orientation;
use image::{AnimationDecoder, Delay, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// How many times an animated image plays before holding on its last frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageLoopCount {
    /// Repeats indefinitely.
    Infinite,
    /// Plays this many times (at least once), then stops on the last frame.
    Finite(u32),
}

/// One frame of a decoded animated image, paired with how long it stays on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedFrame {
    pub image: Arc<Pixels>,
    /// Display duration for this frame, in seconds (always finite and positive).
    pub delay_secs: f64,
}

/// The result of decoding a raster image: either a still image or a multi-frame animation.
#[derive(Debug, Clone, PartialEq)]
pub enum DecodedImage {
    Static(Arc<Pixels>),
    Animated {
        frames: Vec<DecodedFrame>,
        loop_count: ImageLoopCount,
    },
}

impl DecodedImage {
    /// The first frame's pixels (always present).
    pub fn first_frame(&self) -> &Arc<Pixels> {
        match self {
            Self::Static(image) => image,
            Self::Animated { frames, .. } => &frames[0].image,
        }
    }

    /// How many frames this image has (1 for a static image, 2 or more for an animation).
    pub fn frame_count(&self) -> usize {
        match self {
            Self::Static(_) => 1,
            Self::Animated { frames, .. } => frames.len(),
        }
    }

    /// Whether this image has multiple animated frames.
    pub fn is_animated(&self) -> bool {
        matches!(self, Self::Animated { .. })
    }
}

/// What is known of an image without decoding it: its size as it is shown, with its orientation
/// applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageInfo {
    pub width: u32,
    pub height: u32,
}

/// What an image may be: no more pixels than `max_pixels`, which is checked before it is decoded,
/// and decoded no larger than `max_side` on its longer side, by scaling it down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimits {
    pub max_pixels: u64,
    pub max_side: u32,
}

impl ImageLimits {
    pub const DEFAULT_MAX_PIXELS: u64 = 1 << 27;
    pub const DEFAULT_MAX_SIDE: u32 = 8192;

    /// The limits asked for, where 0 is the default.
    pub fn new(max_pixels: u64, max_side: u32) -> Self {
        Self {
            max_pixels: if max_pixels == 0 {
                Self::DEFAULT_MAX_PIXELS
            } else {
                max_pixels
            },
            max_side: if max_side == 0 {
                Self::DEFAULT_MAX_SIDE
            } else {
                max_side
            },
        }
    }
}

impl Default for ImageLimits {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

static MAX_TEXTURE_SIDE: AtomicU32 = AtomicU32::new(8192);

/// The longest side of an image that the GPU takes, which decoding never goes over. 8192 until the
/// device says otherwise.
pub fn max_texture_side() -> u32 {
    MAX_TEXTURE_SIDE.load(Ordering::Relaxed)
}

pub fn set_max_texture_side(side: u32) {
    MAX_TEXTURE_SIDE.store(side.max(1), Ordering::Relaxed);
}

fn swaps_sides(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// Maximum decoded buffer allocation (512 MiB) permitted before rejecting an image as too large.
const MAX_DECODED_BYTES: u64 = 512 << 20;

/// Maximum number of frames decoded from a single animated image.
const MAX_ANIMATION_FRAMES: usize = 4096;

/// Delay used when an animated frame specifies zero duration (matches browser GIF behaviour).
const DEFAULT_ZERO_DELAY_SECS: f64 = 0.1;

/// Minimum delay clamped for tiny non-zero frame durations so malformed files cannot spin the loop.
const MIN_FRAME_DELAY_SECS: f64 = 0.01;

fn image_crate_limits(limits: &ImageLimits) -> image::Limits {
    let mut img_limits = image::Limits::default();
    img_limits.max_alloc = Some(
        limits
            .max_pixels
            .saturating_mul(4)
            .clamp(1 << 20, MAX_DECODED_BYTES),
    );
    img_limits
}

fn decoder_of<'a>(data: &'a [u8], limits: &ImageLimits) -> Result<impl ImageDecoder + 'a, Error> {
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|error| Error::resource(format!("the image can't be read: {error}")))?;
    reader.limits(image_crate_limits(limits));
    reader
        .into_decoder()
        .map_err(|error| Error::resource(format!("not an image that can be decoded: {error}")))
}

fn validate_dimensions(
    decoder: &mut impl ImageDecoder,
    limits: &ImageLimits,
) -> Result<(ImageInfo, Orientation), Error> {
    let (mut width, mut height) = decoder.dimensions();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);

    if swaps_sides(orientation) {
        std::mem::swap(&mut width, &mut height);
    }

    if width == 0 || height == 0 {
        return Err(Error::resource("the image has no pixels"));
    }

    if u64::from(width) * u64::from(height) > limits.max_pixels {
        return Err(Error::resource(format!(
            "the image is {width} x {height} pixels, more than the {} that are allowed",
            limits.max_pixels
        )));
    }

    Ok((ImageInfo { width, height }, orientation))
}

/// The size an image is shown at, read from its header. An error when it is not an image that can
/// be decoded, or has more pixels than the limit.
pub fn probe_image(data: &[u8], limits: &ImageLimits) -> Result<ImageInfo, Error> {
    let mut decoder = decoder_of(data, limits)?;
    let (info, _) = validate_dimensions(&mut decoder, limits)?;

    Ok(info)
}

fn finish_rgba(rgba: RgbaImage, orientation: Orientation, limits: &ImageLimits) -> Arc<Pixels> {
    let rgba = if orientation == Orientation::NoTransforms {
        rgba
    } else {
        let mut dynamic = image::DynamicImage::ImageRgba8(rgba);
        dynamic.apply_orientation(orientation);
        dynamic.into_rgba8()
    };

    let (width, height) = rgba.dimensions();
    let side = limits.max_side.min(max_texture_side()).max(1);

    if width.max(height) <= side {
        return Pixels::new(width, height, rgba.into_raw());
    }

    let scale = f64::from(side) / f64::from(width.max(height));
    let new_width = ((f64::from(width) * scale).round() as u32).max(1);
    let new_height = ((f64::from(height) * scale).round() as u32).max(1);

    Pixels::new(
        new_width,
        new_height,
        shrink(rgba.as_raw(), (width, height), (new_width, new_height)),
    )
}

fn frame_delay_secs(delay: Delay) -> f64 {
    let (numer, denom) = delay.numer_denom_ms();
    if numer == 0 || denom == 0 {
        return DEFAULT_ZERO_DELAY_SECS;
    }

    let secs = (f64::from(numer) / f64::from(denom)) / 1000.0;
    if !secs.is_finite() || secs <= 0.0 {
        DEFAULT_ZERO_DELAY_SECS
    } else {
        secs.max(MIN_FRAME_DELAY_SECS)
    }
}

fn convert_loop_count(count: image::metadata::LoopCount) -> ImageLoopCount {
    match count {
        image::metadata::LoopCount::Infinite => ImageLoopCount::Infinite,
        image::metadata::LoopCount::Finite(n) => ImageLoopCount::Finite(n.get()),
    }
}

fn collect_animation<'a>(
    decoder: impl AnimationDecoder<'a>,
    orientation: Orientation,
    limits: &ImageLimits,
) -> Result<DecodedImage, Error> {
    let loop_count = convert_loop_count(decoder.loop_count());
    let mut frames = Vec::new();
    let mut total_bytes: u64 = 0;

    for frame in decoder.into_frames() {
        let frame = frame
            .map_err(|error| Error::resource(format!("the image can't be decoded: {error}")))?;
        let delay_secs = frame_delay_secs(frame.delay());
        let buffer = frame.into_buffer();
        let (width, height) = buffer.dimensions();

        if width == 0 || height == 0 {
            return Err(Error::resource("the image has no pixels"));
        }

        if u64::from(width) * u64::from(height) > limits.max_pixels {
            return Err(Error::resource(format!(
                "the image is {width} x {height} pixels, more than the {} that are allowed",
                limits.max_pixels
            )));
        }

        let image = finish_rgba(buffer, orientation, limits);
        total_bytes = total_bytes.saturating_add(image.rgba.len() as u64);

        if total_bytes > MAX_DECODED_BYTES {
            return Err(Error::resource(format!(
                "the animated image requires more than {MAX_DECODED_BYTES} decoded bytes"
            )));
        }

        frames.push(DecodedFrame { image, delay_secs });

        if frames.len() > MAX_ANIMATION_FRAMES {
            return Err(Error::resource(format!(
                "the animated image has more than {MAX_ANIMATION_FRAMES} frames"
            )));
        }
    }

    match frames.len() {
        0 => Err(Error::resource("the image has no pixels")),
        1 => Ok(DecodedImage::Static(frames.remove(0).image)),
        _ => Ok(DecodedImage::Animated { frames, loop_count }),
    }
}

/// The pixels of an image, upright, and scaled down to the limits and to what the GPU takes.
/// Thread-safe.
pub fn decode_image(data: &[u8], limits: &ImageLimits) -> Result<Arc<Pixels>, Error> {
    let mut decoder = decoder_of(data, limits)?;
    let (_, orientation) = validate_dimensions(&mut decoder, limits)?;

    let max_bytes = limits
        .max_pixels
        .saturating_mul(4)
        .clamp(1 << 20, MAX_DECODED_BYTES);
    if decoder.total_bytes() > max_bytes {
        return Err(Error::resource(format!(
            "the decoded image requires {} bytes, more than the {} allowed",
            decoder.total_bytes(),
            max_bytes
        )));
    }

    let decoded = image::DynamicImage::from_decoder(decoder)
        .map_err(|error| Error::resource(format!("the image can't be decoded: {error}")))?;

    Ok(finish_rgba(decoded.into_rgba8(), orientation, limits))
}

/// Decodes a raster image, returning all frames with their delays and loop count for animated
/// GIF, animated WebP, and APNG files, or a static image otherwise. Thread-safe.
pub fn decode_image_frames(data: &[u8], limits: &ImageLimits) -> Result<DecodedImage, Error> {
    let format = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|error| Error::resource(format!("the image can't be read: {error}")))?
        .format();

    match format {
        Some(ImageFormat::Png) => {
            let mut decoder = image::codecs::png::PngDecoder::with_limits(
                Cursor::new(data),
                image_crate_limits(limits),
            )
            .map_err(|error| {
                Error::resource(format!("not an image that can be decoded: {error}"))
            })?;
            let (_, orientation) = validate_dimensions(&mut decoder, limits)?;

            if decoder
                .is_apng()
                .map_err(|error| Error::resource(format!("the image can't be decoded: {error}")))?
            {
                let apng = decoder.apng().map_err(|error| {
                    Error::resource(format!("the image can't be decoded: {error}"))
                })?;

                return collect_animation(apng, orientation, limits);
            }

            decode_image(data, limits).map(DecodedImage::Static)
        }
        #[cfg(feature = "image-gif")]
        Some(ImageFormat::Gif) => {
            let mut decoder =
                image::codecs::gif::GifDecoder::new(Cursor::new(data)).map_err(|error| {
                    Error::resource(format!("not an image that can be decoded: {error}"))
                })?;
            decoder
                .set_limits(image_crate_limits(limits))
                .map_err(|error| Error::resource(format!("the image can't be decoded: {error}")))?;
            let (_, orientation) = validate_dimensions(&mut decoder, limits)?;

            collect_animation(decoder, orientation, limits)
        }
        #[cfg(feature = "image-webp")]
        Some(ImageFormat::WebP) => {
            let mut decoder =
                image::codecs::webp::WebPDecoder::new(Cursor::new(data)).map_err(|error| {
                    Error::resource(format!("not an image that can be decoded: {error}"))
                })?;
            let (_, orientation) = validate_dimensions(&mut decoder, limits)?;

            if decoder.has_animation() {
                return collect_animation(decoder, orientation, limits);
            }

            decode_image(data, limits).map(DecodedImage::Static)
        }
        _ => decode_image(data, limits).map(DecodedImage::Static),
    }
}

/// The pixels averaged over the part of the image each of the new ones covers, the colours
/// weighted by their opacity so that what is clear does not tint what is not.
fn shrink(rgba: &[u8], from: (u32, u32), to: (u32, u32)) -> Vec<u8> {
    let (w, h) = (from.0 as usize, from.1 as usize);
    let (nw, nh) = (to.0 as usize, to.1 as usize);
    let mut out = vec![0_u8; nw * nh * 4];

    for y in 0..nh {
        let y0 = ((y as u64 * h as u64) / nh as u64) as usize;
        let y1 = ((((y + 1) as u64 * h as u64) / nh as u64) as usize)
            .max(y0 + 1)
            .min(h);

        for x in 0..nw {
            let x0 = ((x as u64 * w as u64) / nw as u64) as usize;
            let x1 = ((((x + 1) as u64 * w as u64) / nw as u64) as usize)
                .max(x0 + 1)
                .min(w);
            let (mut r, mut g, mut b, mut a) = (0_u64, 0_u64, 0_u64, 0_u64);
            let mut count = 0_u64;

            for sy in y0..y1 {
                for sx in x0..x1 {
                    let p = (sy * w + sx) * 4;
                    let alpha = u64::from(rgba[p + 3]);

                    r += u64::from(rgba[p]) * alpha;
                    g += u64::from(rgba[p + 1]) * alpha;
                    b += u64::from(rgba[p + 2]) * alpha;
                    a += alpha;
                    count += 1;
                }
            }

            let o = (y * nw + x) * 4;

            // What is clear has no colour to give.
            if let Some(half) = a.checked_div(2).filter(|_| a > 0) {
                out[o] = ((r + half) / a) as u8;
                out[o + 1] = ((g + half) / a) as u8;
                out[o + 2] = ((b + half) / a) as u8;
            }

            out[o + 3] = ((a + count / 2) / count.max(1)) as u8;
        }
    }

    out
}

/// Where an image comes from: a file, or encoded bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    File(PathBuf),
    Data(Arc<[u8]>),
}

impl ImageSource {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::File(path.into())
    }

    pub fn data(data: impl Into<Arc<[u8]>>) -> Self {
        Self::Data(data.into())
    }

    /// The encoded bytes. A file that can't be read is a resource error that says which.
    pub fn read(&self) -> Result<Arc<[u8]>, Error> {
        match self {
            Self::Data(data) => Ok(data.clone()),
            Self::File(path) => std::fs::read(path).map(Arc::from).map_err(|error| {
                Error::resource(format!("can't read {}: {error}", path.display()))
            }),
        }
    }

    /// The pixels, within `limits`: see [`decode_image`].
    pub fn decode(&self, limits: &ImageLimits) -> Result<Arc<Pixels>, Error> {
        decode_image(&self.read()?, limits)
    }

    /// All decoded frames for animated formats, or a static image: see [`decode_image_frames`].
    pub fn decode_frames(&self, limits: &ImageLimits) -> Result<DecodedImage, Error> {
        decode_image_frames(&self.read()?, limits)
    }
}

impl From<PathBuf> for ImageSource {
    fn from(path: PathBuf) -> Self {
        Self::File(path)
    }
}

impl From<&Path> for ImageSource {
    fn from(path: &Path) -> Self {
        Self::File(path.to_owned())
    }
}

impl From<Vec<u8>> for ImageSource {
    fn from(data: Vec<u8>) -> Self {
        Self::Data(data.into())
    }
}

impl From<Arc<[u8]>> for ImageSource {
    fn from(data: Arc<[u8]>) -> Self {
        Self::Data(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ExtendedColorType, ImageEncoder};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut file = Vec::new();
        let pixels = vec![200_u8; (width * height * 4) as usize];

        image::codecs::png::PngEncoder::new(&mut file)
            .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
            .unwrap();

        file
    }

    #[test]
    fn a_format_that_is_not_built_is_an_error_that_says_so_and_not_a_panic() {
        // PNM is a format that no feature turns on.
        let pnm = b"P1\n1 1\n1\n";
        let error = decode_image(pnm, &ImageLimits::default()).err().unwrap();

        assert!(
            error
                .to_string()
                .contains("not an image that can be decoded"),
            "{error}"
        );
    }

    /// The head of a JPEG file: enough for the format to be recognised.
    #[cfg(not(feature = "image-jpeg"))]
    #[test]
    fn without_the_jpeg_feature_a_jpeg_is_an_error_that_says_so() {
        let head = [0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F', 0];
        let error = decode_image(&head, &ImageLimits::default()).err().unwrap();

        assert!(
            error
                .to_string()
                .contains("not an image that can be decoded"),
            "{error}"
        );
    }

    #[test]
    fn a_source_decodes_from_data_and_from_a_file() {
        let data = ImageSource::data(png(4, 2));
        let path = std::env::temp_dir().join(format!("elg-source-{}.png", std::process::id()));

        std::fs::write(&path, png(3, 5)).unwrap();

        let from_file = ImageSource::file(&path);
        let (a, b) = (
            data.decode(&ImageLimits::default()).unwrap(),
            from_file.decode(&ImageLimits::default()).unwrap(),
        );

        assert_eq!((a.width, a.height), (4, 2));
        assert_eq!((b.width, b.height), (3, 5));

        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_source_that_is_not_there_or_not_an_image_is_a_resource_error() {
        let missing = ImageSource::file("/no/such/icon.png")
            .decode(&ImageLimits::default())
            .expect_err("an error");

        assert!(
            missing.to_string().contains("/no/such/icon.png"),
            "{missing}"
        );
        assert!(
            ImageSource::data(vec![1, 2, 3])
                .decode(&ImageLimits::default())
                .is_err()
        );
    }

    #[test]
    fn a_large_picture_is_scaled_down_to_the_side_asked_for() {
        let big = ImageSource::data(png(1000, 500));
        let small = big.decode(&ImageLimits::new(0, 256)).unwrap();

        assert_eq!((small.width, small.height), (256, 128));
    }

    #[test]
    fn sources_are_made_from_paths_and_bytes() {
        assert_eq!(
            ImageSource::from(PathBuf::from("a.png")),
            ImageSource::file("a.png")
        );
        assert_eq!(
            ImageSource::from(Path::new("a.png")),
            ImageSource::file("a.png")
        );
        assert_eq!(
            ImageSource::from(vec![1_u8, 2]),
            ImageSource::data(vec![1_u8, 2])
        );
    }

    fn png_solid(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            pixels.extend_from_slice(&rgba);
        }

        image::codecs::png::PngEncoder::new(&mut file)
            .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
            .unwrap();

        file
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                if crc & 1 != 0 {
                    crc = (crc >> 1) ^ 0xEDB8_8320;
                } else {
                    crc >>= 1;
                }
            }
        }
        !crc
    }

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + data.len());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[4..]);
        out.extend_from_slice(&crc.to_be_bytes());
        out
    }

    fn extract_png_chunk(png_bytes: &[u8], target: &[u8; 4]) -> Vec<u8> {
        let mut pos = 8;
        while pos + 12 <= png_bytes.len() {
            let len = u32::from_be_bytes(png_bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let kind = &png_bytes[pos + 4..pos + 8];
            let data = &png_bytes[pos + 8..pos + 8 + len];
            if kind == target {
                return data.to_vec();
            }
            pos += 12 + len;
        }
        panic!("missing PNG chunk");
    }

    /// Builds a valid 2-frame APNG with custom delays (in ms) and loop count (0 = infinite).
    fn apng_two_frames(
        width: u32,
        height: u32,
        first_rgba: [u8; 4],
        second_rgba: [u8; 4],
        delays_ms: [u16; 2],
        num_plays: u32,
    ) -> Vec<u8> {
        let p0 = png_solid(width, height, first_rgba);
        let p1 = png_solid(width, height, second_rgba);
        let ihdr = extract_png_chunk(&p0, b"IHDR");
        let idat0 = extract_png_chunk(&p0, b"IDAT");
        let idat1 = extract_png_chunk(&p1, b"IDAT");

        let mut actl = Vec::with_capacity(8);
        actl.extend_from_slice(&2_u32.to_be_bytes());
        actl.extend_from_slice(&num_plays.to_be_bytes());

        let fctl = |seq: u32, delay_ms: u16| {
            let mut buf = Vec::with_capacity(26);
            buf.extend_from_slice(&seq.to_be_bytes());
            buf.extend_from_slice(&width.to_be_bytes());
            buf.extend_from_slice(&height.to_be_bytes());
            buf.extend_from_slice(&0_u32.to_be_bytes());
            buf.extend_from_slice(&0_u32.to_be_bytes());
            buf.extend_from_slice(&delay_ms.to_be_bytes());
            buf.extend_from_slice(&1000_u16.to_be_bytes());
            buf.push(0); // dispose none
            buf.push(0); // blend source
            buf
        };

        let mut fdat = Vec::with_capacity(4 + idat1.len());
        fdat.extend_from_slice(&2_u32.to_be_bytes());
        fdat.extend_from_slice(&idat1);

        let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
        out.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
        out.extend_from_slice(&png_chunk(b"acTL", &actl));
        out.extend_from_slice(&png_chunk(b"fcTL", &fctl(0, delays_ms[0])));
        out.extend_from_slice(&png_chunk(b"IDAT", &idat0));
        out.extend_from_slice(&png_chunk(b"fcTL", &fctl(1, delays_ms[1])));
        out.extend_from_slice(&png_chunk(b"fdAT", &fdat));
        out.extend_from_slice(&png_chunk(b"IEND", &[]));
        out
    }

    #[test]
    fn static_png_decodes_as_static_and_apng_decodes_all_frames_delays_and_loops() {
        let still = decode_image_frames(&png(4, 4), &ImageLimits::default()).unwrap();
        assert!(!still.is_animated());
        assert_eq!(still.frame_count(), 1);

        let apng = apng_two_frames(4, 2, [255, 0, 0, 255], [0, 0, 255, 255], [60, 120], 3);
        let decoded = decode_image_frames(&apng, &ImageLimits::default()).unwrap();
        let DecodedImage::Animated { frames, loop_count } = decoded else {
            panic!("expected animated APNG");
        };

        assert_eq!(frames.len(), 2);
        assert_eq!(loop_count, ImageLoopCount::Finite(3));
        assert!((frames[0].delay_secs - 0.06).abs() < 1e-4);
        assert!((frames[1].delay_secs - 0.12).abs() < 1e-4);
        assert_eq!(&frames[0].image.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&frames[1].image.rgba[0..4], &[0, 0, 255, 255]);

        let infinite_apng = apng_two_frames(2, 2, [0, 255, 0, 255], [255, 255, 0, 255], [0, 50], 0);
        let DecodedImage::Animated { frames, loop_count } =
            decode_image_frames(&infinite_apng, &ImageLimits::default()).unwrap()
        else {
            panic!("expected infinite animated APNG");
        };
        assert_eq!(loop_count, ImageLoopCount::Infinite);
        assert!((frames[0].delay_secs - DEFAULT_ZERO_DELAY_SECS).abs() < 1e-6);
    }

    #[cfg(feature = "image-gif")]
    #[test]
    fn animated_gif_decodes_all_frames_delays_loop_count_and_respects_max_side() {
        let make_gif = |repeat: image::codecs::gif::Repeat| {
            let mut bytes = Vec::new();
            {
                let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
                encoder.set_repeat(repeat).unwrap();
                let f0 = image::Frame::from_parts(
                    RgbaImage::from_pixel(8, 4, image::Rgba([255, 0, 0, 255])),
                    0,
                    0,
                    Delay::from_numer_denom_ms(40, 1),
                );
                let f1 = image::Frame::from_parts(
                    RgbaImage::from_pixel(8, 4, image::Rgba([0, 255, 0, 255])),
                    0,
                    0,
                    Delay::from_numer_denom_ms(80, 1),
                );
                encoder.encode_frames([f0, f1]).unwrap();
            }
            bytes
        };

        let bytes = make_gif(image::codecs::gif::Repeat::Finite(2));
        let DecodedImage::Animated { frames, loop_count } =
            decode_image_frames(&bytes, &ImageLimits::new(0, 4)).unwrap()
        else {
            panic!("expected animated GIF");
        };

        assert_eq!(frames.len(), 2);
        assert_eq!(loop_count, ImageLoopCount::Finite(2));
        assert_eq!((frames[0].image.width, frames[0].image.height), (4, 2));
        assert!((frames[0].delay_secs - 0.04).abs() < 1e-4);
        assert!((frames[1].delay_secs - 0.08).abs() < 1e-4);
        assert_eq!(&frames[0].image.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&frames[1].image.rgba[0..4], &[0, 255, 0, 255]);

        let infinite = make_gif(image::codecs::gif::Repeat::Infinite);
        let DecodedImage::Animated { loop_count, .. } =
            decode_image_frames(&infinite, &ImageLimits::default()).unwrap()
        else {
            panic!("expected infinite animated GIF");
        };
        assert_eq!(loop_count, ImageLoopCount::Infinite);
    }

    #[cfg(feature = "image-webp")]
    #[test]
    fn animated_webp_decodes_all_frames_delays_and_loop_count() {
        let encode_vp8l = |width: u32, height: u32, rgba: [u8; 4]| {
            let mut pixels = Vec::with_capacity((width * height * 4) as usize);
            for _ in 0..(width * height) {
                pixels.extend_from_slice(&rgba);
            }
            let mut buf = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut buf)
                .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
                .unwrap();
            // Strip the 12-byte RIFF/WEBP header so only the VP8L chunk remains.
            buf[12..].to_vec()
        };

        let write_u24 = |out: &mut Vec<u8>, value: u32| {
            out.push((value & 0xFF) as u8);
            out.push(((value >> 8) & 0xFF) as u8);
            out.push(((value >> 16) & 0xFF) as u8);
        };
        let riff_chunk = |fourcc: &[u8; 4], payload: &[u8]| {
            let mut out = Vec::with_capacity(8 + payload.len() + 1);
            out.extend_from_slice(fourcc);
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(payload);
            if payload.len() % 2 == 1 {
                out.push(0);
            }
            out
        };

        let (w, h) = (4_u32, 2_u32);
        let mut vp8x = Vec::with_capacity(10);
        vp8x.extend_from_slice(&[0x12, 0, 0, 0]); // alpha | animation
        write_u24(&mut vp8x, w - 1);
        write_u24(&mut vp8x, h - 1);

        let mut anim = vec![0, 0, 0, 0];
        anim.extend_from_slice(&4_u16.to_le_bytes()); // 4 loops

        let anmf = |vp8l: &[u8], duration_ms: u32| {
            let mut payload = Vec::with_capacity(16 + vp8l.len());
            write_u24(&mut payload, 0);
            write_u24(&mut payload, 0);
            write_u24(&mut payload, w - 1);
            write_u24(&mut payload, h - 1);
            write_u24(&mut payload, duration_ms);
            payload.push(0x02); // do not blend, do not dispose
            payload.extend_from_slice(vp8l);
            riff_chunk(b"ANMF", &payload)
        };

        let mut body = b"WEBP".to_vec();
        body.extend_from_slice(&riff_chunk(b"VP8X", &vp8x));
        body.extend_from_slice(&riff_chunk(b"ANIM", &anim));
        body.extend_from_slice(&anmf(&encode_vp8l(w, h, [255, 0, 0, 255]), 50));
        body.extend_from_slice(&anmf(&encode_vp8l(w, h, [0, 0, 255, 255]), 100));

        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&(body.len() as u32).to_le_bytes());
        webp.extend_from_slice(&body);

        let DecodedImage::Animated { frames, loop_count } =
            decode_image_frames(&webp, &ImageLimits::default()).unwrap()
        else {
            panic!("expected animated WebP");
        };

        assert_eq!(frames.len(), 2);
        assert_eq!(loop_count, ImageLoopCount::Finite(4));
        assert!((frames[0].delay_secs - 0.05).abs() < 1e-4);
        assert!((frames[1].delay_secs - 0.10).abs() < 1e-4);
        assert_eq!(&frames[0].image.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&frames[1].image.rgba[0..4], &[0, 0, 255, 255]);
    }
}

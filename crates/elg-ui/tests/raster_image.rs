//! Pictures from files and data: their size at once, their pixels after they are decoded, and the
//! limits on them.

mod common;

use common::Window;
use elg_animation::set_frame_time;
use elg_core::ErrorKind;
use elg_core::ui_tasks::run_ui_tasks;
use elg_geometry::{Rect, Size};
use elg_paint::{Color, UnitPoint};
use elg_reactive::State;
use elg_render::display::Command;
use elg_ui::{
    ContentMode, EffectsExt, EnvironmentExt, FlexibleFrameOptions, FontExt, If, Image,
    ImageInterpolation, ImageLimits, ImageRenderingMode, IntoView, ReducedMotionKey, ViewExt,
    decode_image, probe_image, set_max_texture_side, when,
};
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// The tasks that decoders post for the UI thread are shared by the whole process, and a test that
/// waits for pixels must not have them run by another test: such tests take turns.
fn ui() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A PNG of `width` by `height` pixels, all one colour.
fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255]));
    let mut bytes = Cursor::new(Vec::new());

    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("an image that can be written");

    bytes.into_inner()
}

fn size_of(view: impl IntoView) -> Size {
    let window = Window::fill(view.into_view().fixed_size_axes(true, true));

    window.tree.frame(window.root).expect("placed").size()
}

/// What the window has drawn once the decoder is done: the commands of the pictures.
fn drawn(window: &mut Window) -> Vec<elg_render::display::ImageCommand> {
    for _ in 0..500 {
        run_ui_tasks();
        window.frame();

        let commands: Vec<_> = window
            .tree
            .paint(window.root, 1.0)
            .commands
            .into_iter()
            .filter_map(|command| match command {
                Command::Image(image) => Some(image),
                _ => None,
            })
            .collect();

        if !commands.is_empty() {
            return commands;
        }

        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    Vec::new()
}

#[test]
fn a_picture_has_its_size_at_once_divided_by_its_scale_and_is_drawn_when_it_is_decoded() {
    let _turn = ui();
    assert_eq!(
        size_of(Image::data(png(64, 32)).into_view()),
        Size::new(64.0, 32.0)
    );
    assert_eq!(
        size_of(Image::data(png(64, 32)).scale(2.0).into_view()),
        Size::new(32.0, 16.0)
    );

    let mut window = Window::fill(
        Image::data(png(64, 32))
            .into_view()
            .fixed_size_axes(true, true),
    );

    assert!(
        window
            .tree
            .paint(window.root, 1.0)
            .commands
            .iter()
            .all(|command| !matches!(command, Command::Image(_))),
        "nothing is drawn until it is decoded"
    );

    let images = drawn(&mut window);

    assert_eq!(images.len(), 1);
    assert_eq!((images[0].image.width, images[0].image.height), (64, 32));
    assert_eq!(images[0].rect.size(), Size::new(64.0, 32.0));
}

#[test]
fn a_picture_that_is_not_there_or_not_a_picture_takes_no_room_and_draws_nothing() {
    assert_eq!(size_of(Image::file("no-such-file.png")), Size::default());
    assert_eq!(size_of(Image::data(vec![1_u8, 2, 3, 4])), Size::default());
}

#[test]
fn a_resizable_picture_takes_what_is_proposed_and_keeps_its_shape_with_an_aspect_ratio() {
    let window = Window::fill(Image::data(png(64, 32)).resizable().into_view());

    assert_eq!(
        window.tree.frame(window.root).expect("placed").size(),
        Size::new(100.0, 100.0)
    );

    let fitted = Window::fill(
        Image::data(png(64, 32))
            .resizable()
            .into_view()
            .aspect_ratio_with(|o| o.mode(ContentMode::Fit)),
    );

    assert_eq!(
        fitted.tree.frame(fitted.root).expect("placed").size(),
        Size::new(100.0, 50.0)
    );

    let filling = Window::fill(
        Image::data(png(64, 32))
            .resizable()
            .into_view()
            .aspect_ratio_with(|o| o.mode(ContentMode::Fill))
            .frame_flexible(FlexibleFrameOptions::default()),
    );

    assert!(filling.tree.frame(filling.root).is_some());
}

#[test]
fn only_pictures_can_be_made_resizable() {
    let payload = catch_unwind(AssertUnwindSafe(|| {
        Image::system("phosphor.heart").resizable();
    }))
    .expect_err("it panics");
    let error = payload
        .downcast_ref::<elg_core::Error>()
        .expect("with an error");

    assert_eq!(error.kind(), ErrorKind::Usage);
}

#[test]
fn a_picture_with_more_pixels_than_allowed_is_refused_before_it_is_decoded() {
    let data = png(64, 32);
    let error = probe_image(&data, &ImageLimits::new(2047, 0)).unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Resource);
    assert!(
        error
            .to_string()
            .contains("64 x 32 pixels, more than the 2047"),
        "{error}"
    );

    assert_eq!(
        size_of(Image::data(png(64, 32)).max_pixels(2047)),
        Size::default()
    );
    assert_eq!(
        probe_image(&data, &ImageLimits::default()).unwrap().width,
        64
    );

    // What was refused is refused for decoding too, and a limit that is raised lets it through.
    let error = decode_image(&data, &ImageLimits::new(2047, 0)).unwrap_err();

    assert!(error.to_string().contains("more than the 2047"), "{error}");
    assert_eq!(
        probe_image(&data, &ImageLimits::new(1 << 28, 0))
            .unwrap()
            .width,
        64
    );
    assert_eq!(ImageLimits::default().max_pixels, 134_217_728);
    assert_eq!(ImageLimits::default().max_side, 8192);
}

#[test]
fn a_picture_longer_than_the_side_is_scaled_down_as_it_is_decoded_and_keeps_its_point_size() {
    let _turn = ui();
    let decoded = decode_image(&png(64, 32), &ImageLimits::new(0, 16)).unwrap();

    assert_eq!((decoded.width, decoded.height), (16, 8));
    assert_eq!(decoded.rgba.len(), 16 * 8 * 4);

    let mut window = Window::fill(
        Image::data(png(64, 32))
            .max_side(16)
            .into_view()
            .fixed_size_axes(true, true),
    );
    let images = drawn(&mut window);

    assert_eq!((images[0].image.width, images[0].image.height), (16, 8));
    assert_eq!(images[0].rect.size(), Size::new(64.0, 32.0));
}

#[test]
fn what_the_gpu_takes_is_the_most_a_picture_is_decoded_at() {
    let _turn = ui();
    set_max_texture_side(16);

    let decoded = decode_image(&png(64, 32), &ImageLimits::new(0, 100_000)).unwrap();

    set_max_texture_side(8192);

    assert_eq!((decoded.width, decoded.height), (16, 8));
}

#[test]
fn shrinking_weighs_colours_by_how_opaque_they_are() {
    // A pixel that is opaque blue and one that is clear green become blue, half as opaque.
    let mut picture = image::RgbaImage::new(2, 1);

    picture.put_pixel(0, 0, image::Rgba([0, 0, 255, 255]));
    picture.put_pixel(1, 0, image::Rgba([0, 255, 0, 0]));

    let mut bytes = Cursor::new(Vec::new());

    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();

    let decoded = decode_image(&bytes.into_inner(), &ImageLimits::new(0, 1)).unwrap();

    assert_eq!((decoded.width, decoded.height), (1, 1));
    assert_eq!(&decoded.rgba[..], &[0, 0, 255, 128][..]);
}

#[test]
fn the_same_source_is_decoded_once_for_all_the_views_that_show_it() {
    let _turn = ui();
    let data = png(8, 8);
    let mut window = Window::fill(
        elg_ui::HStack::new()
            .child(Image::data(data.clone()))
            .child(Image::data(data))
            .into_view()
            .fixed_size_axes(true, true),
    );
    let images = drawn(&mut window);

    // Both show the same pixels.
    assert!(!images.is_empty());

    for _ in 0..50 {
        run_ui_tasks();
        window.frame();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    let images: Vec<_> = window
        .tree
        .paint(window.root, 1.0)
        .commands
        .into_iter()
        .filter_map(|command| match command {
            Command::Image(image) => Some(image),
            _ => None,
        })
        .collect();

    assert_eq!(images.len(), 2);
    assert_eq!(images[0].image.id(), images[1].image.id());
}

/// A JPEG of 3 by 2 pixels that says in its EXIF data how it is to be turned.
fn jpeg_with_orientation(orientation: u8) -> Vec<u8> {
    let picture = image::RgbImage::from_pixel(3, 2, image::Rgb([20, 120, 220]));
    let mut bytes = Cursor::new(Vec::new());

    picture
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .expect("a JPEG");

    let jpeg = bytes.into_inner();
    let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08".to_vec();

    // One entry: the orientation, a short.
    exif.extend_from_slice(&[
        0,
        1,
        0x01,
        0x12,
        0,
        3,
        0,
        0,
        0,
        1,
        0,
        orientation,
        0,
        0,
        0,
        0,
        0,
        0,
    ]);

    let mut out = vec![0xff, 0xd8, 0xff, 0xe1];

    out.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&exif);
    out.extend_from_slice(&jpeg[2..]);

    out
}

#[test]
fn a_picture_is_upright_by_the_orientation_that_its_exif_data_gives() {
    let limits = ImageLimits::default();

    assert_eq!(
        probe_image(&jpeg_with_orientation(1), &limits)
            .unwrap()
            .width,
        3
    );

    let turned = probe_image(&jpeg_with_orientation(6), &limits).unwrap();

    assert_eq!((turned.width, turned.height), (2, 3));

    let decoded = decode_image(&jpeg_with_orientation(6), &limits).unwrap();

    assert_eq!((decoded.width, decoded.height), (2, 3));
}

#[test]
fn an_image_is_made_from_a_source_as_from_the_file_or_the_data_it_names() {
    let _turn = ui();
    let from_source = Image::source(elg_ui::ImageSource::data(png(8, 4)));
    let from_bytes = Image::source(png(8, 4));

    assert_eq!(size_of(from_source.into_view()), Size::new(8.0, 4.0));
    assert_eq!(size_of(from_bytes.into_view()), Size::new(8.0, 4.0));
}

fn png_solid(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let picture = image::RgbaImage::from_pixel(width, height, image::Rgba(rgba));
    let mut bytes = Cursor::new(Vec::new());

    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("a PNG");

    bytes.into_inner()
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
    out.extend_from_slice(&crc32(&out[4..]).to_be_bytes());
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
        buf.push(0);
        buf.push(0);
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

fn paint_list(window: &mut Window) -> elg_ui::DisplayList {
    run_ui_tasks();
    window.frame();
    window.relayout();
    window.tree.paint(window.root, 1.0)
}

fn images_in(list: &elg_ui::DisplayList) -> Vec<elg_render::display::ImageCommand> {
    let mut out = Vec::new();
    elg_render::display::visit_commands(&list.commands, &mut |command| {
        if let Command::Image(image) = command {
            out.push(image.clone());
        }
    });
    out
}

#[test]
fn interpolation_and_template_rendering_mode_flow_to_image_command() {
    let _turn = ui();
    let fg = State::new(Color::rgb(0.2, 0.4, 0.8));
    let mut window = Window::fill(
        Image::data(png(16, 16))
            .interpolation(ImageInterpolation::Nearest)
            .rendering_mode(ImageRenderingMode::Template)
            .into_view()
            .foreground_style(fg),
    );

    let commands = drawn(&mut window);
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].interpolation, ImageInterpolation::Nearest);
    assert_eq!(commands[0].tint, Some(Color::rgb(0.2, 0.4, 0.8)));

    fg.set(Color::rgb(0.9, 0.1, 0.1));
    let updated = images_in(&paint_list(&mut window));
    assert_eq!(updated[0].tint, Some(Color::rgb(0.9, 0.1, 0.1)));

    let mut original = Window::fill(
        Image::data(png(8, 8))
            .rendering_mode(ImageRenderingMode::Original)
            .into_view()
            .foreground_style(Color::rgb(0.9, 0.1, 0.1)),
    );
    let orig_cmds = drawn(&mut original);
    assert_eq!(orig_cmds[0].interpolation, ImageInterpolation::Linear);
    assert_eq!(orig_cmds[0].tint, None);
}

#[test]
fn crop_updates_natural_size_and_uv_and_rejects_empty_or_invalid_rects() {
    let _turn = ui();
    let uv = State::new(Rect::new(0.25, 0.5, 0.5, 0.25));
    let mut window = Window::fill(
        Image::data(png(80, 40))
            .crop(uv)
            .into_view()
            .fixed_size_axes(true, true),
    );

    let cmds = drawn(&mut window);
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].rect.size(), Size::new(40.0, 10.0));
    assert_eq!(cmds[0].uv, Rect::new(0.25, 0.5, 0.5, 0.25));

    // Reactive crop updates both natural size and emitted UV.
    uv.set(Rect::new(0.0, 0.0, 0.25, 0.5));
    let cmds = images_in(&paint_list(&mut window));
    assert_eq!(cmds[0].rect.size(), Size::new(20.0, 20.0));
    assert_eq!(cmds[0].uv, Rect::new(0.0, 0.0, 0.25, 0.5));

    // Empty or non-finite crop produces zero size and draws nothing without panicking.
    uv.set(Rect::new(f32::NAN, 0.0, 0.5, 0.5));
    let list = paint_list(&mut window);
    assert!(images_in(&list).is_empty());
}

#[test]
fn content_mode_fit_and_fill_respect_focal_unit_point_and_crop() {
    let _turn = ui();

    // 100x50 landscape in 100x100 frame: Fit with TOP aligns to y=0, BOTTOM aligns to y=50.
    let mut fit_top = Window::sized(
        Image::data(png(100, 50)).content_mode_with(ContentMode::Fit, |o| o.anchor(UnitPoint::TOP)),
        100.0,
        100.0,
    );
    let cmds = drawn(&mut fit_top);
    assert_eq!(cmds[0].rect, Rect::new(0.0, 0.0, 100.0, 50.0));
    assert_eq!(cmds[0].uv, Rect::new(0.0, 0.0, 1.0, 1.0));

    let mut fit_bottom = Window::sized(
        Image::data(png(100, 50))
            .content_mode(ContentMode::Fit)
            .content_position(UnitPoint::BOTTOM),
        100.0,
        100.0,
    );
    let cmds = drawn(&mut fit_bottom);
    assert_eq!(cmds[0].rect, Rect::new(0.0, 50.0, 100.0, 50.0));

    // 100x200 portrait in 100x100 frame: Fill with TOP crops to top half UV (0, 0, 1, 0.5).
    let mut fill_top = Window::sized(
        Image::data(png(100, 200))
            .content_mode_with(ContentMode::Fill, |o| o.anchor(UnitPoint::TOP)),
        100.0,
        100.0,
    );
    let cmds = drawn(&mut fill_top);
    assert_eq!(cmds[0].rect, Rect::new(0.0, 0.0, 100.0, 100.0));
    assert_eq!(cmds[0].uv, Rect::new(0.0, 0.0, 1.0, 0.5));

    // Fill with CENTER crops to middle half UV (0, 0.25, 1, 0.5).
    let mut fill_center = Window::sized(
        Image::data(png(100, 200)).content_mode(ContentMode::Fill),
        100.0,
        100.0,
    );
    let cmds = drawn(&mut fill_center);
    assert_eq!(cmds[0].rect, Rect::new(0.0, 0.0, 100.0, 100.0));
    assert_eq!(cmds[0].uv, Rect::new(0.0, 0.25, 1.0, 0.5));

    // Combined with .crop(): right half of 200x200 (100x200) filled with TOP into 100x100.
    let mut fill_cropped = Window::sized(
        Image::data(png(200, 200))
            .crop(Rect::new(0.5, 0.0, 0.5, 1.0))
            .content_mode_with(ContentMode::Fill, |o| o.anchor(UnitPoint::TOP)),
        100.0,
        100.0,
    );
    let cmds = drawn(&mut fill_cropped);
    assert_eq!(cmds[0].rect, Rect::new(0.0, 0.0, 100.0, 100.0));
    assert_eq!(cmds[0].uv, Rect::new(0.5, 0.0, 0.5, 0.5));
}

#[test]
fn animated_apng_advances_on_frame_clock_pauses_cleanly_and_respects_reduced_motion_and_visibility()
{
    let _turn = ui();
    set_frame_time(1.0);

    let data = apng_two_frames(4, 4, [255, 0, 0, 255], [0, 0, 255, 255], [100, 200], 0);
    let playing = State::new(true);
    let reduced = State::new(false);
    let visible = State::new(true);
    let mounted = State::new(true);
    let opacity = State::new(1.0_f32);

    let mut window = Window::fill(
        If::new(
            mounted,
            when(
                visible,
                Image::data(data)
                    .playing(playing)
                    .into_view()
                    .opacity(opacity),
            ),
        )
        .into_view()
        .environment::<ReducedMotionKey>(reduced),
    );

    // Wait for background decode to finish.
    let initial = drawn(&mut window);
    assert_eq!(initial.len(), 1);
    assert_eq!(&initial[0].image.rgba[0..4], &[255, 0, 0, 255]);

    // First paint at t = 1.0 schedules wake_at = 1.1 (100ms delay for frame 0).
    let list = paint_list(&mut window);
    assert!(!list.animating);
    assert!((list.wake_at.expect("scheduled") - 1.1).abs() < 1e-4);

    // Advance to t = 1.1 -> switches to frame 1 (blue) and schedules wake_at = 1.3 (200ms).
    set_frame_time(1.1);
    let list = paint_list(&mut window);
    let imgs = images_in(&list);
    assert_eq!(&imgs[0].image.rgba[0..4], &[0, 0, 255, 255]);
    assert!((list.wake_at.expect("scheduled") - 1.3).abs() < 1e-4);

    // Advance to t = 1.15 (50ms into frame 1), then pause: holds frame 1 with zero idle wakeups.
    set_frame_time(1.15);
    playing.set(false);
    let list = paint_list(&mut window);
    let imgs = images_in(&list);
    assert_eq!(&imgs[0].image.rgba[0..4], &[0, 0, 255, 255]);
    assert!(!list.animating);
    assert_eq!(list.wake_at, None);

    // Time passes while paused: still frame 1, still zero wakeups.
    set_frame_time(2.0);
    let list = paint_list(&mut window);
    let imgs = images_in(&list);
    assert_eq!(&imgs[0].image.rgba[0..4], &[0, 0, 255, 255]);
    assert!(!list.animating);
    assert_eq!(list.wake_at, None);

    // Resuming continues with the remaining 150ms of frame 1, then wraps back to frame 0.
    playing.set(true);
    let list = paint_list(&mut window);
    assert!((list.wake_at.expect("resumed") - 2.15).abs() < 1e-4);
    set_frame_time(2.15);
    let list = paint_list(&mut window);
    let imgs = images_in(&list);
    assert_eq!(&imgs[0].image.rgba[0..4], &[255, 0, 0, 255]);

    // Reduced motion pauses on frame 0 with zero idle wakeups.
    set_frame_time(2.25);
    let _ = paint_list(&mut window); // now on frame 1
    reduced.set(true);
    let list = paint_list(&mut window);
    let imgs = images_in(&list);
    assert_eq!(&imgs[0].image.rgba[0..4], &[255, 0, 0, 255]);
    assert_eq!(list.wake_at, None);
    assert!(!list.animating);
    reduced.set(false);

    // Hidden via opacity(0.0) schedules zero wakeups.
    opacity.set(0.0);
    let list = paint_list(&mut window);
    assert_eq!(list.wake_at, None);
    assert!(!list.animating);
    opacity.set(1.0);

    // Hidden via when(false) schedules zero wakeups.
    visible.set(false);
    let list = paint_list(&mut window);
    assert_eq!(list.wake_at, None);
    assert!(!list.animating);
    visible.set(true);

    // Unmounted via If(false) schedules zero wakeups.
    mounted.set(false);
    let list = paint_list(&mut window);
    assert_eq!(list.wake_at, None);
    assert!(!list.animating);

    set_frame_time(0.0);
}

#[test]
fn finite_loop_count_animation_stops_on_last_frame_with_zero_wakeups() {
    let _turn = ui();
    set_frame_time(0.0);

    // 1 loop: frame 0 (50ms red) -> frame 1 (50ms blue) -> stops on blue.
    let data = apng_two_frames(4, 4, [255, 0, 0, 255], [0, 0, 255, 255], [50, 50], 1);
    let mut window = Window::fill(Image::data(data));

    let initial = drawn(&mut window);
    assert_eq!(&initial[0].image.rgba[0..4], &[255, 0, 0, 255]);

    set_frame_time(0.05);
    let list = paint_list(&mut window);
    assert_eq!(&images_in(&list)[0].image.rgba[0..4], &[0, 0, 255, 255]);
    assert!(list.wake_at.is_some());

    set_frame_time(0.10);
    let list = paint_list(&mut window);
    assert_eq!(&images_in(&list)[0].image.rgba[0..4], &[0, 0, 255, 255]);
    assert_eq!(list.wake_at, None);
    assert!(!list.animating);

    set_frame_time(0.0);
}

#[test]
fn raster_image_updates_new_properties_in_place_without_replacing_element() {
    let _turn = ui();
    let version = State::new(0_u32);
    let data = png(64, 32);
    let items = elg_ui::Prop::from_fn(move || vec![(1_u32, version.get())]);

    let mut window = Window::sized(
        elg_ui::VStack::new()
            .spacing(0.0)
            .child(elg_ui::ForEach::new(
                items,
                |item| item.0,
                move |item| {
                    let img = Image::data(data.clone());
                    if item.1 == 0 {
                        img.interpolation(ImageInterpolation::Linear)
                            .rendering_mode(ImageRenderingMode::Original)
                            .content_mode_with(ContentMode::Fit, |o| o.anchor(UnitPoint::TOP))
                            .into_view()
                    } else {
                        img.interpolation(ImageInterpolation::Nearest)
                            .rendering_mode(ImageRenderingMode::Template)
                            .crop(Rect::new(0.0, 0.0, 0.5, 1.0))
                            .content_mode_with(ContentMode::Fill, |o| o.anchor(UnitPoint::BOTTOM))
                            .into_view()
                    }
                },
            ))
            .into_view()
            .foreground_style(Color::rgb(0.3, 0.6, 0.9)),
        100.0,
        100.0,
    );

    let find_image_id = |window: &Window| {
        let mut stack = vec![window.root];
        while let Some(id) = stack.pop() {
            if window.tree.name(id) == Some("Image") {
                return Some(id);
            }
            stack.extend(window.tree.children(id));
        }
        None
    };

    let initial_cmds = drawn(&mut window);
    assert_eq!(initial_cmds[0].interpolation, ImageInterpolation::Linear);
    assert_eq!(initial_cmds[0].tint, None);
    let before_id = find_image_id(&window).expect("image mounted");

    version.set(1);
    let list = paint_list(&mut window);
    let after_id = find_image_id(&window).expect("image still mounted");
    assert_eq!(before_id, after_id, "updated in place");

    let updated = images_in(&list);
    assert_eq!(updated[0].interpolation, ImageInterpolation::Nearest);
    assert_eq!(updated[0].tint, Some(Color::rgb(0.3, 0.6, 0.9)));
    assert_eq!(updated[0].uv, Rect::new(0.0, 0.0, 0.5, 1.0));
}

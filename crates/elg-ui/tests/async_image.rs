//! A picture fetched from a URL: its phases, its limits, and what is kept of it.

mod common;

use common::Window;
use elg_animation::set_frame_time;
use elg_core::ui_tasks::run_ui_tasks;
use elg_geometry::Rect;
use elg_paint::{Color, UnitPoint};
use elg_ui::{
    AsyncImageOptions, AsyncImagePhase, ContentMode, FontExt, ImageCacheOptions,
    ImageInterpolation, ImageRenderingMode, View, async_image, async_image_with, clear_image_cache,
    set_image_cache,
};
use std::cell::RefCell;
use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 200, 10, 255]));
    let mut bytes = Cursor::new(Vec::new());

    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("a PNG");

    bytes.into_inner()
}

fn animated_gif() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        encoder
            .set_repeat(image::codecs::gif::Repeat::Infinite)
            .unwrap();
        let f0 = image::Frame::from_parts(
            image::RgbaImage::from_pixel(16, 8, image::Rgba([255, 0, 0, 255])),
            0,
            0,
            image::Delay::from_numer_denom_ms(100, 1),
        );
        let f1 = image::Frame::from_parts(
            image::RgbaImage::from_pixel(16, 8, image::Rgba([0, 255, 0, 255])),
            0,
            0,
            image::Delay::from_numer_denom_ms(100, 1),
        );
        encoder.encode_frames([f0, f1]).unwrap();
    }
    bytes
}

struct Server {
    port: u16,
    hits: Arc<AtomicUsize>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                counted.fetch_add(1, Ordering::Relaxed);
                std::thread::spawn(move || answer(stream));
            }
        });

        Self { port, hits }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

fn answer(mut stream: TcpStream) {
    let mut request = Vec::new();
    let mut byte = [0_u8; 1];

    while !request.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }

        request.push(byte[0]);
    }

    let path = String::from_utf8_lossy(&request)
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_owned();
    let (status, body) = match path.as_str() {
        "/small.png" => ("200 OK", png(64, 32)),
        "/anim.gif" => ("200 OK", animated_gif()),
        "/page.html" => ("200 OK", b"<html>not a picture</html>".to_vec()),
        _ => ("404 Not Found", b"no".to_vec()),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nCache-Control: max-age=600\r\nConnection: close\r\n\r\n",
        body.len()
    );

    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
}

/// The process shares the tasks that the fetching threads post, so tests that wait take turns.
fn ui() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    let turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

    // Nothing of the tests is kept in the folders of the user.
    set_image_cache(ImageCacheOptions {
        disk: false,
        ..ImageCacheOptions::default()
    });

    turn
}

/// The kinds of the phases that the view was asked for, as the last one it was asked for.
type Seen = Rc<RefCell<Vec<String>>>;

fn recording(seen: &Seen) -> impl Fn(AsyncImagePhase) -> View + 'static {
    let seen = seen.clone();

    move |phase| {
        seen.borrow_mut().push(match &phase {
            AsyncImagePhase::Loading => "loading".to_owned(),
            AsyncImagePhase::Success(_) => "success".to_owned(),
            AsyncImagePhase::Failure(why) => format!("failure: {why}"),
        });

        View::empty()
    }
}

/// Mounts a view of `url` and waits for it to leave loading.
fn load(url: &str, options: AsyncImageOptions) -> Vec<String> {
    let seen: Seen = Rc::default();
    let mut window = Window::fill(async_image_with(url, options, recording(&seen)));

    for _ in 0..500 {
        run_ui_tasks();
        window.frame();

        if seen.borrow().len() > 1 {
            break;
        }

        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    std::mem::take(&mut *seen.borrow_mut())
}

#[test]
fn a_view_is_loading_and_then_has_the_picture_or_why_not() {
    let _turn = ui();

    clear_image_cache();

    let server = Server::start();
    let options = AsyncImageOptions::default();

    assert_eq!(
        load(&server.url("/small.png"), options),
        ["loading", "success"]
    );

    let page = load(&server.url("/page.html"), options);

    assert_eq!(page[0], "loading");
    assert!(page[1].starts_with("failure: "), "{page:?}");

    let missing = load(&server.url("/nowhere"), options);

    assert!(missing[1].contains("404"), "{missing:?}");
}

#[test]
fn a_picture_with_more_pixels_than_the_view_allows_fails_with_the_limit_named() {
    let _turn = ui();

    clear_image_cache();

    let server = Server::start();
    let seen = load(
        &server.url("/small.png"),
        AsyncImageOptions {
            max_pixels: 2047,
            ..AsyncImageOptions::default()
        },
    );

    assert!(
        seen[1].contains("64 x 32 pixels, more than the 2047"),
        "{seen:?}"
    );
}

#[test]
fn what_was_fetched_is_kept_and_the_limits_are_those_of_each_view() {
    let _turn = ui();

    clear_image_cache();

    let server = Server::start();
    let url = server.url("/small.png");

    assert_eq!(load(&url, AsyncImageOptions::default())[1], "success");
    assert_eq!(server.hits.load(Ordering::Relaxed), 1);

    // The same URL again is not fetched, and still has to pass the limits of its own view.
    assert_eq!(load(&url, AsyncImageOptions::default())[1], "success");
    assert_eq!(server.hits.load(Ordering::Relaxed), 1);

    let strict = load(
        &url,
        AsyncImageOptions {
            max_pixels: 100,
            ..AsyncImageOptions::default()
        },
    );

    assert!(
        strict.iter().any(|phase| phase.starts_with("failure")),
        "{strict:?}"
    );
    assert_eq!(server.hits.load(Ordering::Relaxed), 1);

    clear_image_cache();

    assert_eq!(load(&url, AsyncImageOptions::default())[1], "success");
    assert_eq!(server.hits.load(Ordering::Relaxed), 2);
}

#[test]
fn the_view_without_content_shows_the_picture_in_the_room_it_has() {
    let _turn = ui();

    clear_image_cache();

    let server = Server::start();
    let mut window = Window::fill(async_image(
        server.url("/small.png"),
        AsyncImageOptions {
            content_mode: Some(elg_ui::ContentMode::Fit),
            ..AsyncImageOptions::default()
        },
    ));
    let mut drawn = false;

    for _ in 0..500 {
        run_ui_tasks();
        window.frame();
        window.relayout();

        drawn = window
            .tree
            .paint(window.root, 1.0)
            .commands
            .iter()
            .any(|command| matches!(command, elg_render::display::Command::Image(_)));

        if drawn {
            break;
        }

        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    assert!(drawn);
}

#[test]
fn what_is_fetched_is_kept_on_disk_unless_the_view_or_the_cache_says_not() {
    let _turn = ui();
    let directory = std::env::temp_dir().join(format!("elg-async-image-{}", std::process::id()));

    let _ = std::fs::remove_dir_all(&directory);

    set_image_cache(ImageCacheOptions {
        directory: Some(directory.clone()),
        ..ImageCacheOptions::default()
    });
    clear_image_cache();

    let server = Server::start();
    let files = || {
        std::fs::read_dir(&directory).map_or(0, |buckets| {
            buckets
                .flatten()
                .map(|bucket| {
                    std::fs::read_dir(bucket.path()).map_or(0, |files| files.flatten().count())
                })
                .sum::<usize>()
        })
    };
    let off = AsyncImageOptions {
        disk_cache: false,
        ..AsyncImageOptions::default()
    };

    assert_eq!(load(&server.url("/small.png"), off)[1], "success");
    assert_eq!(files(), 0, "the view said not");

    clear_image_cache();

    assert_eq!(
        load(&server.url("/small.png"), AsyncImageOptions::default())[1],
        "success"
    );
    assert_eq!(files(), 1);

    clear_image_cache();

    assert_eq!(files(), 0);

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn async_image_animates_fetched_gif_and_applies_options() {
    let _turn = ui();
    clear_image_cache();
    set_frame_time(5.0);

    let server = Server::start();
    let mut window = Window::sized(
        async_image(
            server.url("/anim.gif"),
            AsyncImageOptions {
                content_mode: Some(ContentMode::Fill),
                content_position: UnitPoint::LEADING,
                interpolation: ImageInterpolation::Nearest,
                rendering_mode: ImageRenderingMode::Template,
                ..AsyncImageOptions::default()
            },
        )
        .foreground_style(Color::rgb(0.1, 0.2, 0.3)),
        100.0,
        100.0,
    );

    let mut first = None;
    for _ in 0..500 {
        run_ui_tasks();
        window.frame();
        window.relayout();

        let list = window.tree.paint(window.root, 1.0);
        if let Some(elg_render::display::Command::Image(cmd)) = list
            .commands
            .iter()
            .find(|c| matches!(c, elg_render::display::Command::Image(_)))
        {
            first = Some((cmd.clone(), list.wake_at));
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let (cmd0, wake0) = first.expect("animated GIF fetched and decoded");
    assert_eq!(cmd0.interpolation, ImageInterpolation::Nearest);
    assert_eq!(cmd0.tint, Some(Color::rgb(0.1, 0.2, 0.3)));
    // 16x8 landscape filled into 100x100 with LEADING anchor shows left half UV (0, 0, 0.5, 1).
    assert_eq!(cmd0.uv, Rect::new(0.0, 0.0, 0.5, 1.0));
    assert_eq!(&cmd0.image.rgba[0..4], &[255, 0, 0, 255]);
    assert!(wake0.is_some());

    set_frame_time(5.1);
    let list = window.tree.paint(window.root, 1.0);
    let cmd1 = list
        .commands
        .iter()
        .find_map(|c| match c {
            elg_render::display::Command::Image(img) => Some(img),
            _ => None,
        })
        .expect("second frame drawn");
    assert_eq!(&cmd1.image.rgba[0..4], &[0, 255, 0, 255]);

    set_frame_time(0.0);
}

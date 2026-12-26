//! Videos played by the system's own player (AVFoundation on macOS, Media Foundation on Windows), through the backend
//! of this system: a file of a second with sound (`support/media/second.mp4`, H.264 and AAC, 64 by 48 pixels at 15
//! pictures a second, which both systems decode without anything installed), played to its end, looped, and files
//! that fail. Linux plays videos with GStreamer, which `video_playback` tests with files it makes. Where Media
//! Foundation is not installed (an N edition of Windows, Windows Server without its feature) the tests say so and end
//! well, and fail when `ELG_MEDIA_REQUIRED=1`.
//!
//! One program that runs its tests in turn on the main thread, and runs the main thread's loop while it waits, as an
//! app's main thread does: AVFoundation tells what becomes of a player on the main queue.

use elg_core::ui_tasks::run_ui_tasks;
use elg_geometry::Size;
use elg_media::{MediaBackend, VideoPlayer};
use elg_reactive::run_due_timers;
use elg_render::display::PixelFormat;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn backend() -> Arc<dyn MediaBackend> {
    elg_platform::media::backend().expect("this system has a media backend")
}

fn second() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/media/second.mp4")
}

/// Runs what the UI thread runs until `done`, which takes `seconds` at most.
fn pump_until(seconds: u64, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);

    while Instant::now() < deadline {
        run_ui_tasks();
        run_due_timers(elg_core::seconds_now());

        if done() {
            return true;
        }

        run_main_loop(Duration::from_millis(5));
    }

    false
}

/// Runs the loop of the main thread for `time`, which is where AVFoundation tells a player what became of it.
#[cfg(target_os = "macos")]
fn run_main_loop(time: Duration) {
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const std::ffi::c_void;
        fn CFRunLoopRunInMode(
            mode: *const std::ffi::c_void,
            seconds: f64,
            return_after_source: u8,
        ) -> i32;
    }

    // SAFETY: the loop of the thread this runs on, the main thread, in its default mode.
    unsafe {
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, time.as_secs_f64(), 0);
    }
}

#[cfg(not(target_os = "macos"))]
fn run_main_loop(time: Duration) {
    std::thread::sleep(time);
}

fn open(path: &Path) -> VideoPlayer {
    VideoPlayer::with_backend(&backend(), &path.to_string_lossy())
}

fn a_video_opens_paused_and_knows_its_length_and_the_size_of_its_picture() {
    let player = open(&second());

    assert!(
        pump_until(20, || player.is_ready()
            && player.natural_size().width > 0.0),
        "paused open: ready={}, size={:?}, error={:?}",
        player.is_ready(),
        player.natural_size(),
        player.error()
    );
    assert!(!player.is_playing());
    assert_eq!(player.error(), "");
    assert_eq!(player.natural_size(), Size::new(64.0, 48.0));
    assert!(
        (player.duration() - 1.0).abs() < 0.3,
        "{}",
        player.duration()
    );

    // The first picture is there, though it has not been played: NV12 from AVFoundation, BGRA from Media Foundation.
    let frame = player.feed().source().frame().expect("the first picture");
    let length = match frame.format {
        PixelFormat::Nv12 => 64 * 48 + 64 * 24,
        PixelFormat::Bgra => 64 * 48 * 4,
        other => panic!("a picture of {other:?}"),
    };

    assert_eq!((frame.width, frame.height), (64, 48));
    assert_eq!(frame.pixels.len(), length);
}

fn a_video_plays_to_its_end_and_stops_and_can_be_played_again() {
    let player = open(&second());

    assert!(pump_until(20, || player.is_ready()));

    player.set_muted(true);
    player.play();

    assert!(player.is_playing());
    assert!(pump_until(20, || !player.is_playing()), "it did not end");
    assert!(
        (player.time() - player.duration()).abs() < 0.3,
        "{} of {}",
        player.time(),
        player.duration()
    );

    // Played again from the end, it starts at the start and ends again.
    player.play();

    assert!(player.is_playing());
    assert!(pump_until(2, || player.time() < player.duration() - 0.3
        || !player.is_playing()));
    assert!(
        pump_until(20, || !player.is_playing()),
        "it did not end the second time"
    );
}

fn a_video_with_sound_takes_the_volume_and_the_mute() {
    let player = open(&second());

    player.set_volume(0.3);
    player.set_muted(true);

    assert!(pump_until(20, || player.is_ready()));

    player.play();

    assert!(pump_until(20, || !player.is_playing()), "it did not end");
    assert_eq!(player.error(), "");
    assert_eq!(player.volume(), 0.3);
    assert!(player.is_muted());
}

fn a_video_that_loops_goes_on_past_its_end() {
    let player = open(&second());

    assert!(pump_until(20, || player.is_ready()));

    player.set_muted(true);
    player.set_looping(true);
    player.play();

    // The video is a second long: after two and a half it is still playing, and has been back to the start.
    let mut went_back = false;
    let mut highest = 0.0_f64;
    let start = Instant::now();

    pump_until(3, || {
        highest = highest.max(player.time());
        went_back |= highest > 0.5 && player.time() < highest - 0.4;

        start.elapsed() > Duration::from_millis(2600)
    });

    assert!(player.is_playing(), "a looping video does not stop");
    assert!(
        went_back,
        "the position never went back; the highest was {highest}"
    );

    player.pause();
}

fn a_file_that_is_not_there_or_not_a_video_says_so() {
    let missing_path = std::env::temp_dir()
        .join("elg-no-such-dir")
        .join("missing.mp4");
    let missing = open(&missing_path);

    assert!(pump_until(20, || !missing.error().is_empty()));
    assert!(
        missing.error().starts_with("can't play"),
        "{}",
        missing.error()
    );
    assert!(!missing.is_ready());

    let text = std::env::temp_dir().join(format!("elg-{}-not-a-video.mp4", std::process::id()));

    std::fs::write(&text, b"this is not a video").unwrap();

    let wrong = open(&text);

    assert!(pump_until(20, || !wrong.error().is_empty()));
    assert!(wrong.error().starts_with("can't play"), "{}", wrong.error());

    std::fs::remove_file(text).ok();
}

fn the_cameras_of_the_system_are_listed_with_names() {
    for camera in backend().cameras() {
        assert!(!camera.id.is_empty());
        assert!(
            !camera.name.is_empty(),
            "the camera {} has no name",
            camera.id
        );
    }
}

type Test = (&'static str, fn());

const TESTS: &[Test] = &[
    (
        "a video opens paused and knows its length and the size of its picture",
        a_video_opens_paused_and_knows_its_length_and_the_size_of_its_picture,
    ),
    (
        "a video plays to its end and stops and can be played again",
        a_video_plays_to_its_end_and_stops_and_can_be_played_again,
    ),
    (
        "a video with sound takes the volume and the mute",
        a_video_with_sound_takes_the_volume_and_the_mute,
    ),
    (
        "a video that loops goes on past its end",
        a_video_that_loops_goes_on_past_its_end,
    ),
    (
        "a file that is not there or not a video says so",
        a_file_that_is_not_there_or_not_a_video_says_so,
    ),
    (
        "the cameras of the system are listed with names",
        the_cameras_of_the_system_are_listed_with_names,
    ),
];

/// Whether the system has its player: Windows may not have Media Foundation.
fn has_a_player() -> bool {
    let player = open(&second());

    // Let Media Foundation finish its first open before dropping the probe and timing a fresh player.
    let started = Instant::now();
    let timeout = if cfg!(windows) { 60 } else { 20 };
    let resolved = pump_until(timeout, || player.is_ready() || !player.error().is_empty());

    if cfg!(windows) {
        println!(
            "video_files: Media Foundation probe after {:?}: ready={}, error={:?}",
            started.elapsed(),
            player.is_ready(),
            player.error()
        );
        assert!(
            resolved,
            "Media Foundation probe timed out after {timeout}s"
        );
    }

    let missing = player
        .error()
        .contains("Media Foundation is not on this system");

    if missing && std::env::var_os("ELG_MEDIA_REQUIRED").is_some() {
        panic!("ELG_MEDIA_REQUIRED is set and {}", player.error());
    }

    if missing {
        println!("video_files: {}, skipping", player.error());
    }

    !missing
}

#[cfg(any(target_os = "macos", windows))]
fn main() {
    if !has_a_player() {
        return;
    }

    let mut failed = 0;

    for (name, test) in TESTS {
        let passed = std::panic::catch_unwind(test).is_ok();

        println!(
            "video_files: {name} ... {}",
            if passed { "ok" } else { "FAILED" }
        );
        failed += usize::from(!passed);
    }

    if failed > 0 {
        eprintln!("video_files: {failed} of {} failed", TESTS.len());
        std::process::exit(1);
    }
}

/// Linux plays videos with GStreamer, which `video_playback` tests.
#[cfg(not(any(target_os = "macos", windows)))]
fn main() {
    let _ = (TESTS, has_a_player);

    println!("video_files: the system's own player is tested on macOS and Windows");
}

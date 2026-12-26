//! The render thread: what it draws, shows and says about each frame, run on a real device (the CPU
//! one when `ELG_GPU_SOFTWARE=1`) with presenters that keep what they are shown.

use elg_core::Error;
use elg_core::profile::{Profiler, set_profiler};
use elg_geometry::{CornerRadii, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_render::display::{Command, RectCommand, Scene};
use elg_render::gpu::{GpuContext, GpuOptions};
use elg_render::{
    FrameMailbox, FrameOutcome, FrameResult, OffscreenPresenter, Prepared, Presenter, Record,
    RenderCommand, RenderThread, WindowFrame, WindowId,
};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(30);

/// Notes the names of the zones that began, in the thread of whoever runs them.
struct ZoneNames(Mutex<Vec<&'static str>>);

impl Profiler for ZoneNames {
    fn zone_begin(&self, name: &'static str) {
        // A test that panicked while it looked at the names must not make the render thread of every other test
        // panic as it begins a zone.
        let mut names = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if !names.contains(&name) {
            names.push(name);
        }
    }

    fn zone_end(&self) {}

    fn plot(&self, _: &'static str, _: i64) {}

    fn frame_mark(&self) {}

    fn message(&self, _: &str) {}
}

static ZONES: ZoneNames = ZoneNames(Mutex::new(Vec::new()));

type LoseDevice = Arc<dyn Fn() + Send + Sync>;

struct Harness {
    thread: RenderThread,
    mailbox: Arc<FrameMailbox<RenderCommand>>,
    lose_device: Arc<Mutex<Option<LoseDevice>>>,
}

/// A render thread on a real device, or `None` on a machine with no adapter.
fn start() -> Option<Harness> {
    let mailbox = Arc::new(FrameMailbox::new());
    let lose_device = Arc::new(Mutex::new(None));
    let slot = lose_device.clone();

    let started = RenderThread::start_with_context(mailbox.clone(), move || {
        let context = GpuContext::new(GpuOptions::from_env())?;

        *slot.lock().unwrap() = Some(context.loss_trigger());

        Ok(Prepared {
            context,
            first: None,
        })
    });

    match started {
        Ok(thread) => Some(Harness {
            thread,
            mailbox,
            lose_device,
        }),
        Err(error) => {
            assert!(
                std::env::var("ELG_GPU_REQUIRED").is_err(),
                "no adapter, and ELG_GPU_REQUIRED is set: {error}"
            );
            eprintln!("skipping: {error}");

            None
        }
    }
}

impl Harness {
    /// Adds a window shown by a presenter that keeps what it is shown.
    fn add(&self, id: u32) -> Arc<Mutex<Record>> {
        let (presenter, record) = OffscreenPresenter::new();

        self.mailbox.post_command(RenderCommand::AddWindow {
            window: WindowId(id),
            make_presenter: Box::new(move |_| Ok(Box::new(presenter) as Box<dyn Presenter>)),
        });

        record
    }

    fn post(&self, id: u32, scene: &Arc<Scene>, show_again: bool) -> u64 {
        let size = (scene.size.width as u32, scene.size.height as u32);
        let mut frame = WindowFrame::new(WindowId(id), size, 1.0, scene.clone());

        frame.show_again = show_again;

        self.mailbox.post_frame(frame)
    }

    fn wait(&self, sequence: u64) {
        assert!(
            self.mailbox.wait_until_done(sequence, LONG),
            "the render thread did not get to {sequence}"
        );
    }

    fn results(&self) -> Vec<FrameResult> {
        let mut out = Vec::new();

        self.mailbox.take_results(&mut out, false);

        out
    }
}

fn result(window: u32, sequence: u64, outcome: FrameOutcome) -> FrameResult {
    FrameResult {
        window: WindowId(window),
        sequence,
        outcome,
        timings: Default::default(),
    }
}

fn bar(x: f32, color: Color) -> Arc<Scene> {
    let command = Command::Rect(RectCommand {
        rect: Rect::new(x, 4.0, 10.0, 12.0),
        radii: CornerRadii::default(),
        fill: ShapeStyle::Color(color),
        border: Color::CLEAR,
        border_width: 0.0,
    });

    Arc::new(Scene {
        size: Size::new(40.0, 20.0),
        scale: 1.0,
        background: Color::BLACK,
        commands: vec![command],
    })
}

fn red() -> Color {
    Color::new(1.0, 0.0, 0.0, 1.0)
}

fn count(record: &Arc<Mutex<Record>>) -> u64 {
    record.lock().unwrap().count
}

#[test]
fn each_frame_is_answered_with_its_sequence_and_what_became_of_it() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let a = bar(5.0, red());

    // The first frame is drawn and shown.
    let first = h.post(1, &a, false);
    h.wait(first);

    assert_eq!(h.results(), vec![result(1, first, FrameOutcome::Presented)]);
    assert_eq!(count(&record), 1);
    assert_eq!(record.lock().unwrap().size, (40, 20));

    // The same frame again has no damage, and shows nothing.
    let same = h.post(1, &a, false);
    h.wait(same);

    assert_eq!(h.results(), vec![result(1, same, FrameOutcome::NoDamage)]);
    assert_eq!(count(&record), 1);

    // Asked to show the window again, it does.
    let again = h.post(1, &a, true);
    h.wait(again);

    assert_eq!(h.results(), vec![result(1, again, FrameOutcome::Presented)]);
    assert_eq!(count(&record), 2);

    // A frame that was shown gives the window's pixels: red where the bar is.
    let pixels = record.lock().unwrap().pixels.clone();
    let at = |x: usize, y: usize| &pixels[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4];

    assert_eq!(at(8, 8), &[255, 0, 0, 255]);
    assert_eq!(at(30, 8), &[0, 0, 0, 255]);

    assert_eq!(h.thread.error(), None);
    // A device error would be logged and nothing more; tests count them.
    assert_eq!(h.thread.device_errors(), 0);
}

#[test]
fn a_hidden_window_draws_and_shows_nothing_and_says_so() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let a = bar(5.0, red());
    let b = bar(20.0, red());

    let first = h.post(1, &a, false);
    h.wait(first);
    h.results();

    h.mailbox.post_command(RenderCommand::SetVisible {
        window: WindowId(1),
        visible: false,
    });

    // A frame that differs from the last one drawn is hidden; one that does not has no damage.
    let changed = h.post(1, &b, false);
    let unchanged = h.post(1, &a, false);

    h.wait(unchanged);

    // The two were one batch or two: the later answers for the earlier when they were merged.
    let results = h.results();
    let last = results.last().unwrap();

    assert_eq!(last.sequence, unchanged);
    assert_eq!(last.outcome, FrameOutcome::NoDamage);
    assert!(
        results
            .iter()
            .all(|r| r.sequence == changed || r.sequence == unchanged)
    );
    assert_eq!(count(&record), 1, "nothing was shown while hidden");

    // Shown again, the window shows the newest frame it was given while it was hidden, and that
    // answers for no frame: it is waited for before the next one is posted, as the thread would show
    // that frame instead if both were in one batch.
    h.mailbox.post_command(RenderCommand::SetVisible {
        window: WindowId(1),
        visible: true,
    });

    let deadline = Instant::now() + LONG;

    while count(&record) < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(
        count(&record),
        2,
        "the frame it kept was not shown after SetVisible"
    );
    assert!(h.results().is_empty());

    let back = h.post(1, &b, false);
    h.wait(back);

    assert_eq!(h.results(), vec![result(1, back, FrameOutcome::Presented)]);
    assert_eq!(count(&record), 3);
    // A device error would be logged and nothing more; tests count them.
    assert_eq!(h.thread.device_errors(), 0);
}

/// Holds the render thread inside the batch that has this command, until the sender is used.
fn hold(h: &Harness) -> mpsc::Sender<()> {
    let (release, wait) = mpsc::channel::<()>();

    h.mailbox.post_command(RenderCommand::AddWindow {
        window: WindowId(1000),
        make_presenter: Box::new(move |_| {
            let _ = wait.recv_timeout(LONG);
            let (presenter, _) = OffscreenPresenter::new();

            Ok(Box::new(presenter) as Box<dyn Presenter>)
        }),
    });

    // Let the thread take the batch and get into the command.
    std::thread::sleep(Duration::from_millis(100));

    release
}

#[test]
fn commands_run_before_the_frames_of_their_batch_and_removed_windows_are_not_drawn() {
    let Some(h) = start() else { return };
    let eight = h.add(8);
    let a = bar(5.0, red());

    let first = h.post(8, &a, false);
    h.wait(first);
    h.results();

    let release = hold(&h);

    // All of this is one batch. A frame posted before the command that adds its window is drawn.
    let before_add = h.post(5, &a, false);
    let five = h.add(5);

    // A window that is added and removed in the batch draws nothing.
    let six = h.add(6);
    h.mailbox
        .post_command(RenderCommand::RemoveWindow(WindowId(6)));
    h.post(6, &a, false);

    // A window with a pending frame that is removed is not drawn either.
    h.post(8, &bar(9.0, red()), false);
    h.mailbox
        .post_command(RenderCommand::RemoveWindow(WindowId(8)));

    // And a window nobody added has no frames drawn.
    let last = h.post(77, &a, false);

    release.send(()).unwrap();
    h.wait(last);

    assert_eq!(
        h.results(),
        vec![result(5, before_add, FrameOutcome::Presented)]
    );
    assert_eq!(count(&five), 1);
    assert_eq!(count(&six), 0);
    assert_eq!(
        count(&eight),
        1,
        "the frame pending when it was removed was dropped"
    );
    // A device error would be logged and nothing more; tests count them.
    assert_eq!(h.thread.device_errors(), 0);
}

#[test]
fn a_frame_that_could_not_be_shown_has_no_outcome_and_the_next_one_answers_for_it() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let a = bar(5.0, red());
    let b = bar(20.0, red());

    let first = h.post(1, &a, false);
    h.wait(first);
    h.results();

    // The surface is lost: the changed frame is drawn and cannot be shown.
    record.lock().unwrap().lose_surface = true;

    let lost = h.post(1, &b, false);
    h.wait(lost);

    // No outcome yet; the image is shown on the new surface by a later try, whole, and that
    // answers for the frame that could not be shown.
    let deadline = Instant::now() + LONG;

    while count(&record) < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    h.wait(lost);

    assert_eq!(count(&record), 2);
    assert_eq!(record.lock().unwrap().surfaces, 2, "a new surface was made");
    assert_eq!(h.results(), vec![result(1, lost, FrameOutcome::Presented)]);
    assert!(record.lock().unwrap().damage.is_empty(), "the whole window");

    let pixels = record.lock().unwrap().pixels.clone();

    assert_eq!(
        &pixels[(8 * 40 + 24) * 4..(8 * 40 + 24) * 4 + 4],
        &[255, 0, 0, 255]
    );

    // The scene has not changed since, and a frame of it has nothing to show.
    let next = h.post(1, &b, false);
    h.wait(next);

    assert_eq!(h.results(), vec![result(1, next, FrameOutcome::NoDamage)]);
    // A device error would be logged and nothing more; tests count them.
    assert_eq!(h.thread.device_errors(), 0);
}

#[test]
fn what_was_drawn_but_not_shown_is_shown_by_the_next_frame_even_when_it_draws_nothing() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let a = bar(5.0, red());
    let b = bar(20.0, red());

    let first = h.post(1, &a, false);
    h.wait(first);
    h.results();

    // The surface is not ready: the changed frame is drawn and not shown, and no surface is made.
    record.lock().unwrap().skip_next = true;

    let skipped = h.post(1, &b, false);
    h.wait(skipped);

    // Nothing was shown, and no surface was made.
    assert_eq!(record.lock().unwrap().surfaces, 1);

    // The scene has nothing new to draw, and the window still gets to show what was drawn, on a
    // later try, answering for the frame that could not be shown.
    let deadline = Instant::now() + LONG;

    while count(&record) < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    h.wait(skipped);

    assert_eq!(count(&record), 2);
    assert_eq!(
        h.results(),
        vec![result(1, skipped, FrameOutcome::Presented)]
    );

    let pixels = record.lock().unwrap().pixels.clone();

    assert_eq!(
        &pixels[(8 * 40 + 24) * 4..(8 * 40 + 24) * 4 + 4],
        &[255, 0, 0, 255]
    );
    // A device error would be logged and nothing more; tests count them.
    assert_eq!(h.thread.device_errors(), 0);
}

#[test]
fn a_lost_device_is_replaced_and_every_window_is_drawn_again() {
    let Some(h) = start() else { return };
    let one = h.add(1);
    let two = h.add(2);

    let a = h.post(1, &bar(5.0, red()), false);
    let b = h.post(2, &bar(25.0, Color::new(0.0, 1.0, 0.0, 1.0)), false);

    h.wait(b.max(a));
    h.results();

    assert_eq!((count(&one), count(&two)), (1, 1));

    let before = (
        one.lock().unwrap().pixels.clone(),
        two.lock().unwrap().pixels.clone(),
    );

    // The device is lost while nothing is happening.
    let lose = h.lose_device.lock().unwrap().clone().unwrap();

    // Nobody wakes the thread: the loss itself does.
    lose();

    let deadline = Instant::now() + LONG;

    while (count(&one) < 2 || count(&two) < 2) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(
        (count(&one), count(&two)),
        (2, 2),
        "both windows were shown again"
    );
    assert_eq!(one.lock().unwrap().pixels, before.0);
    assert_eq!(two.lock().unwrap().pixels, before.1);
    assert_eq!(h.thread.error(), None);
    assert!(
        h.results().is_empty(),
        "no frame of the UI thread's was answered by it"
    );
}

#[test]
fn a_thread_that_is_asked_to_stop_stops_and_waiters_are_let_go() {
    let Some(h) = start() else { return };

    h.add(1);

    let started = Instant::now();
    let Harness {
        thread, mailbox, ..
    } = h;

    assert!(thread.stop(), "it stopped");

    assert!(started.elapsed() < Duration::from_secs(5));

    // Closed: a wait for anything returns at once and posts are refused.
    assert!(mailbox.wait_until_done(u64::MAX, Duration::ZERO));
    assert_eq!(
        mailbox.post_command(RenderCommand::RemoveWindow(WindowId(1))),
        1
    );
}

#[test]
fn a_context_that_cannot_be_made_is_the_error_start_returns() {
    let mailbox = Arc::new(FrameMailbox::new());

    let started =
        RenderThread::start_with_context(mailbox, || Err(Error::gpu("no device for you")));

    let Err(error) = started else {
        panic!("it started");
    };

    assert_eq!(error.message(), "no device for you");
}

const REGULAR: &[u8] = include_bytes!("../../elg-text/tests/data/NotoSans-Regular-golden.ttf");

fn word_scene(fonts: &elg_text::FontLibrary, font: elg_text::FontId) -> Arc<Scene> {
    text_scene(fonts, font, "HELLO", 120.0)
}

/// `text`, white on black, in a window `width` points wide.
fn text_scene(
    fonts: &elg_text::FontLibrary,
    font: elg_text::FontId,
    text: &str,
    width: f32,
) -> Arc<Scene> {
    let layout = fonts
        .layout(text, &elg_text::LayoutOptions::new(font, 24.0))
        .expect("the font is registered");

    let run = elg_render::display::GlyphRun::from_layout(
        fonts,
        &layout,
        elg_text::FieldKind::Multi,
        24.0,
        Color::WHITE,
        elg_geometry::Point::new(4.0, 4.0),
        layout.width(),
        elg_text::TextAlignment::Leading,
        1.0,
    )
    .remove(0);

    Arc::new(Scene {
        size: Size::new(width, 40.0),
        scale: 1.0,
        background: Color::BLACK,
        commands: vec![run],
    })
}

/// A library with the test font in it, and the font.
fn test_fonts() -> (Arc<elg_text::FontLibrary>, elg_text::FontId) {
    let mut library = elg_text::FontLibrary::new();
    let font = library
        .register(
            REGULAR,
            0,
            elg_text::FontDescription {
                family: "Noto Sans".into(),
                weight: elg_text::Weight::REGULAR,
                italic: false,
            },
        )
        .expect("the test font loads");

    (Arc::new(library), font)
}

/// Waits until the pixels of the window show `lit` or more lit pixels.
fn wait_until_lit(record: &Arc<Mutex<Record>>, lit_pixels: usize) -> bool {
    let deadline = Instant::now() + LONG;

    while lit(&record.lock().unwrap().pixels) < lit_pixels && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    lit(&record.lock().unwrap().pixels) >= lit_pixels
}

fn lit(pixels: &[u8]) -> usize {
    pixels.chunks(4).filter(|p| p[0] > 128).count()
}

#[test]
fn text_whose_glyphs_arrive_later_is_drawn_again_without_a_new_frame_and_an_idle_thread_waits() {
    let Some(h) = start() else { return };
    let record = h.add(1);

    let mut library = elg_text::FontLibrary::new();
    let font = library
        .register(
            REGULAR,
            0,
            elg_text::FontDescription {
                family: "Noto Sans".into(),
                weight: elg_text::Weight::REGULAR,
                italic: false,
            },
        )
        .expect("the test font loads");
    let fonts = Arc::new(library);

    h.mailbox
        .post_command(RenderCommand::SetFonts(fonts.clone()));

    let scene = word_scene(&fonts, font);
    let sequence = h.post(1, &scene, false);

    h.wait(sequence);

    // The frame the UI thread posted is the only one answered, whatever is drawn after it.
    assert_eq!(
        h.results(),
        vec![result(1, sequence, FrameOutcome::Presented)]
    );

    // The glyphs are made on other threads; when they are in, the window is drawn again.
    let deadline = Instant::now() + LONG;

    while lit(&record.lock().unwrap().pixels) < 60 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    let drawn = record.lock().unwrap().pixels.clone();

    assert!(
        lit(&drawn) > 60,
        "the text is drawn: {} pixels",
        lit(&drawn)
    );
    assert!(h.results().is_empty(), "nothing was asked for the redraw");

    // The same scene, drawn whole by a renderer that waits for its glyphs.
    let Ok(context) = GpuContext::new(GpuOptions::from_env()) else {
        return;
    };
    let mut reference = elg_render::gpu::FrameRenderer::new();

    reference.set_fonts(fonts);
    reference.set_full_redraw(true);
    reference.render_sized(&context, &scene, (120, 40));

    let expected = reference.image().unwrap().read_pixels(&context);
    let worst = drawn
        .iter()
        .zip(&expected)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();

    assert!(worst <= 1, "{worst}");

    // With nothing left to do, the thread waits: it does not go round and round.
    std::thread::sleep(Duration::from_millis(100));

    let before = h.thread.turns();

    std::thread::sleep(Duration::from_millis(300));

    assert!(
        h.thread.turns() - before <= 1,
        "{} turns while idle",
        h.thread.turns() - before
    );
    // A device error would be logged and nothing more; tests count them.
    assert_eq!(h.thread.device_errors(), 0);
}

/// The files in `dir`, which does not exist until something is kept in it.
fn files_in(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |entries| entries.count())
}

#[test]
fn the_fields_of_the_glyphs_a_window_draws_are_kept_in_the_cache_folder_the_thread_was_given() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let dir = std::env::temp_dir().join(format!("elg-render-thread-glyphs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let mut library = elg_text::FontLibrary::new();
    let font = library
        .register(
            REGULAR,
            0,
            elg_text::FontDescription {
                family: "Noto Sans".into(),
                weight: elg_text::Weight::REGULAR,
                italic: false,
            },
        )
        .expect("the test font loads");
    let fonts = Arc::new(library);

    h.mailbox
        .post_command(RenderCommand::SetFonts(fonts.clone()));
    h.mailbox.post_command(RenderCommand::SetGlyphCache(Some(
        elg_text::GlyphCache::new(&dir),
    )));

    let sequence = h.post(1, &word_scene(&fonts, font), false);

    h.wait(sequence);

    // The fields are made on other threads, and each is kept as it is made: "HELLO" has four letters.
    let deadline = Instant::now() + LONG;

    while files_in(&dir) < 4 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    assert!(files_in(&dir) >= 4, "{} fields were kept", files_in(&dir));
    assert!(count(&record) >= 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn windows_that_show_the_same_text_make_its_glyph_fields_once() {
    let Some(h) = start() else { return };
    let (one, two) = (h.add(1), h.add(2));
    let (fonts, font) = test_fonts();

    h.mailbox
        .post_command(RenderCommand::SetFonts(fonts.clone()));

    let scene = word_scene(&fonts, font);

    h.post(1, &scene, false);
    h.post(2, &scene, false);

    assert!(wait_until_lit(&one, 60) && wait_until_lit(&two, 60));

    // The thread says how many fields were made at the end of each batch of work, after the pixels of the batch
    // were handed over, so that a window that is lit may be ahead of the count: one more frame is a batch that
    // ends with the count of everything made until then.
    let settled = h.post(1, &scene, false);

    h.wait(settled);

    // The glyphs of "HELLO" are four: H, E, L and O. The count is of the atlases the windows draw from, each
    // once, so a window with an atlas of its own would make it eight.
    assert_eq!(h.thread.glyph_fields_made(), 4);
    assert_eq!(h.thread.device_errors(), 0);
}

#[test]
fn after_a_lost_device_the_text_of_two_windows_is_drawn_again_from_a_new_atlas() {
    let Some(h) = start() else { return };
    let (one, two) = (h.add(1), h.add(2));
    let (fonts, font) = test_fonts();

    h.mailbox
        .post_command(RenderCommand::SetFonts(fonts.clone()));

    let scene = word_scene(&fonts, font);

    h.post(1, &scene, false);
    h.post(2, &scene, false);

    assert!(wait_until_lit(&one, 60) && wait_until_lit(&two, 60));

    let before = (
        one.lock().unwrap().pixels.clone(),
        two.lock().unwrap().pixels.clone(),
    );
    let shown = (count(&one), count(&two));

    // The device is lost while nothing is happening, and replaced.
    let lose = h.lose_device.lock().unwrap().clone().unwrap();

    lose();

    let deadline = Instant::now() + LONG;

    while (count(&one) <= shown.0 || count(&two) <= shown.1) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    // Both are drawn again, with the text, which the new atlas has made again for the new device.
    assert!(count(&one) > shown.0 && count(&two) > shown.1);
    assert!(wait_until_lit(&one, 60) && wait_until_lit(&two, 60));

    let worst = |now: &[u8], was: &[u8]| now.iter().zip(was).map(|(a, b)| a.abs_diff(*b)).max();

    assert!(worst(&one.lock().unwrap().pixels, &before.0) <= Some(1));
    assert!(worst(&two.lock().unwrap().pixels, &before.1) <= Some(1));
    assert_eq!(h.thread.error(), None);
}

#[test]
fn a_window_shown_again_shows_the_frame_it_missed_without_a_new_one() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let a = bar(5.0, red());
    let b = bar(20.0, red());

    let first = h.post(1, &a, false);
    h.wait(first);
    h.results();

    h.mailbox.post_command(RenderCommand::SetVisible {
        window: WindowId(1),
        visible: false,
    });

    let hidden = h.post(1, &b, false);
    h.wait(hidden);

    assert_eq!(h.results(), vec![result(1, hidden, FrameOutcome::Hidden)]);
    assert_eq!(count(&record), 1);

    // Nothing is posted: the window is only shown again.
    h.mailbox.post_command(RenderCommand::SetVisible {
        window: WindowId(1),
        visible: true,
    });

    let deadline = Instant::now() + LONG;

    while count(&record) < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(count(&record), 2, "the newest frame was shown");

    let pixels = record.lock().unwrap().pixels.clone();

    assert_eq!(
        &pixels[(8 * 40 + 24) * 4..(8 * 40 + 24) * 4 + 4],
        &[255, 0, 0, 255]
    );
    assert!(h.results().is_empty(), "no frame was asked for");
    // A device error would be logged and nothing more; tests count them.
    assert_eq!(h.thread.device_errors(), 0);
}

#[test]
fn an_image_that_could_not_be_shown_is_tried_again_without_new_input() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let a = bar(5.0, red());
    let b = bar(20.0, red());

    let first = h.post(1, &a, false);
    h.wait(first);
    h.results();

    record.lock().unwrap().skip_next = true;

    let skipped = h.post(1, &b, false);
    h.wait(skipped);

    // Nothing more is posted; the image is shown on a later try.
    let deadline = Instant::now() + LONG;

    while count(&record) < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(count(&record), 2);
    // A device error would be logged and nothing more; tests count them.
    assert_eq!(h.thread.device_errors(), 0);
}

#[test]
fn a_device_lost_again_and_again_with_nothing_to_draw_does_not_end_the_thread() {
    let Some(h) = start() else { return };

    // Windows are added and hidden, so there is nothing to draw on a new device.
    let record = h.add(1);
    h.mailbox.post_command(RenderCommand::SetVisible {
        window: WindowId(1),
        visible: false,
    });

    let first = h.post(1, &bar(5.0, red()), false);
    h.wait(first);

    for _ in 0..4 {
        let lose = h.lose_device.lock().unwrap().clone().unwrap();

        lose();
        std::thread::sleep(Duration::from_millis(200));
    }

    assert_eq!(h.thread.error(), None);

    // And it still works: the window is shown again, and drawn on the newest device.
    h.mailbox.post_command(RenderCommand::SetVisible {
        window: WindowId(1),
        visible: true,
    });

    let deadline = Instant::now() + LONG;

    while count(&record) < 1 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(count(&record), 1);
    assert_eq!(h.thread.error(), None);
}

#[test]
fn a_window_with_no_size_is_not_drawn_and_says_it_is_hidden() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let a = bar(5.0, red());

    // What a minimized window can be: nothing to draw into.
    let mut flat = WindowFrame::new(WindowId(1), (0, 0), 1.0, a.clone());

    flat.show_again = false;

    let none = h.mailbox.post_frame(flat);

    h.wait(none);

    assert_eq!(h.results(), vec![result(1, none, FrameOutcome::Hidden)]);
    assert_eq!(count(&record), 0);

    // It has a size again, and is drawn.
    let back = h.post(1, &a, false);

    h.wait(back);

    assert_eq!(h.results(), vec![result(1, back, FrameOutcome::Presented)]);
    assert_eq!(count(&record), 1);
    assert_eq!(h.thread.device_errors(), 0);
}

#[test]
fn a_device_lost_before_an_image_is_shown_again_answers_for_the_frame_that_had_no_outcome() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let a = bar(5.0, red());
    let b = bar(20.0, red());

    let first = h.post(1, &a, false);
    h.wait(first);
    h.results();

    // The changed frame is drawn and cannot be shown, and neither can anything until the device has
    // been replaced; it has no outcome.
    record.lock().unwrap().skip_before_generation = Some(1);

    let skipped = h.post(1, &b, false);
    h.wait(skipped);

    // The device is lost, and the window is drawn on a new one, which shows it.
    let lose = h.lose_device.lock().unwrap().clone().unwrap();

    lose();

    let deadline = Instant::now() + LONG;

    while count(&record) < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }

    // Whoever waits for the frame is answered, once, however it came to be shown.
    let deadline = Instant::now() + LONG;
    let mut answers = Vec::new();

    while answers.is_empty() && Instant::now() < deadline {
        answers = h.results();
        std::thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(answers, vec![result(1, skipped, FrameOutcome::Presented)]);

    std::thread::sleep(Duration::from_millis(150));

    assert!(h.results().is_empty(), "it is not answered twice");
}

#[test]
fn a_thread_that_does_not_stop_in_time_says_so_and_finishes_by_itself_later() {
    let Some(h) = start() else { return };

    // The thread is held inside a command for longer than stopping waits.
    let release = hold(&h);

    let Harness {
        thread, mailbox, ..
    } = h;
    let started = Instant::now();

    assert!(!thread.stop(), "it did not stop in time");
    assert!(started.elapsed() >= elg_render::STOP_TIMEOUT);

    // Let go of it, and it ends by itself: the mailbox is closed when it is done.
    release.send(()).unwrap();

    assert!(mailbox.wait_until_done(u64::MAX, LONG));
}

/// A source of frames that wakes whoever asked when there is a new one.
#[derive(Debug)]
struct Wakes {
    id: u64,
    frame: Mutex<Option<elg_render::display::VideoFrame>>,
    wakers: Mutex<Vec<std::sync::Weak<dyn Fn() + Send + Sync>>>,
}

impl Wakes {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            id: elg_render::display::next_source_id(),
            frame: Mutex::new(None),
            wakers: Mutex::new(Vec::new()),
        })
    }

    /// Shows a picture of one grey and tells the windows that show it.
    fn show(&self, frame_id: u64, grey: u8) {
        *self.frame.lock().unwrap() = Some(elg_render::display::VideoFrame {
            source: self.id,
            frame_id,
            width: 4,
            height: 4,
            format: elg_render::display::PixelFormat::Bgra,
            matrix: elg_render::display::YuvMatrix::Bt601,
            full_range: true,
            pixels: vec![grey; 4 * 4 * 4].into(),
            external: None,
        });

        for waker in self.wakers.lock().unwrap().iter() {
            if let Some(wake) = waker.upgrade() {
                wake();
            }
        }
    }
}

impl elg_render::display::FrameSource for Wakes {
    fn id(&self) -> u64 {
        self.id
    }

    fn version(&self) -> u64 {
        self.frame
            .lock()
            .unwrap()
            .as_ref()
            .map_or(0, |frame| frame.frame_id)
    }

    fn frame(&self) -> Option<elg_render::display::VideoFrame> {
        self.frame.lock().unwrap().clone()
    }

    fn watch(&self, wake: &Arc<dyn Fn() + Send + Sync>) {
        self.wakers.lock().unwrap().push(Arc::downgrade(wake));
    }
}

#[test]
fn a_window_showing_a_source_of_video_is_drawn_again_when_the_source_has_a_new_frame() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let source = Wakes::new();

    source.show(1, 0);

    let scene = Arc::new(Scene {
        size: Size::new(16.0, 16.0),
        scale: 1.0,
        background: Color::BLACK,
        commands: vec![Command::Video(elg_render::display::VideoCommand {
            rect: Rect::new(0.0, 0.0, 16.0, 16.0),
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            source: source.clone(),
            frame_version: 1,
            opacity: 1.0,
            content_mode: None,
        })],
    });
    let sequence = h.post(1, &scene, false);

    h.wait(sequence);

    assert_eq!(h.results().len(), 1);

    let first = record.lock().unwrap().pixels.clone();

    assert!(first.chunks(4).all(|p| p[0] < 40), "black at first");

    // A new frame, and no new frame from the UI thread: the window is drawn from it all the same.
    source.show(2, 255);

    let deadline = Instant::now() + LONG;

    while record.lock().unwrap().pixels.chunks(4).any(|p| p[0] < 200) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    let second = record.lock().unwrap().pixels.clone();

    assert!(
        second.chunks(4).all(|p| p[0] > 200),
        "white after the new frame"
    );
    assert!(h.results().is_empty(), "nothing was asked for the redraw");
}

#[test]
fn pipelines_go_to_the_folder_that_the_pipeline_cache_is_set_to() {
    // Only a device with a pipeline cache of wgpu's keeps one here: the render thread has no backend of a
    // platform, which keeps the shaders of Direct3D 12.
    let Ok(probe) = GpuContext::new(GpuOptions::from_env()) else {
        return;
    };

    if !probe
        .device
        .features()
        .contains(wgpu::Features::PIPELINE_CACHE)
    {
        eprintln!("skipping: {:?} has no pipeline cache", probe.info().backend);
        return;
    }

    drop(probe);

    let Some(h) = start() else { return };
    let dir = std::env::temp_dir().join(format!("elg-thread-pipelines-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    h.mailbox.post_command(RenderCommand::SetPipelineCache(
        elg_render::gpu::PipelineCacheSettings::in_folder(&dir),
    ));
    let _record = h.add(1);
    let sequence = h.post(1, &bar(0.0, Color::WHITE), false);

    h.wait(sequence);

    let files = std::fs::read_dir(&dir).map_or(0, |entries| entries.count());

    assert_eq!(files, 1, "the pipelines of the frame were kept");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_source_with_more_frames_than_the_screen_shows_has_its_window_drawn_once_a_refresh_at_most() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let source = Wakes::new();

    // A screen of 50 Hz: a refresh every 20 ms.
    h.mailbox.post_command(RenderCommand::SetRefreshRate {
        window: WindowId(1),
        millihertz: 50_000,
    });
    source.show(1, 0);

    let scene = Arc::new(Scene {
        size: Size::new(16.0, 16.0),
        scale: 1.0,
        background: Color::BLACK,
        commands: vec![Command::Video(elg_render::display::VideoCommand {
            rect: Rect::new(0.0, 0.0, 16.0, 16.0),
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            source: source.clone(),
            frame_version: 1,
            opacity: 1.0,
            content_mode: None,
        })],
    });
    let sequence = h.post(1, &scene, false);

    h.wait(sequence);

    // A new frame each millisecond for 400 ms, with nothing from the UI thread.
    let before = record.lock().unwrap().count;
    let began = Instant::now();
    let mut frame = 2;

    while began.elapsed() < Duration::from_millis(400) {
        source.show(frame, (frame % 200) as u8);
        frame += 1;
        std::thread::sleep(Duration::from_millis(1));
    }

    let elapsed = began.elapsed().as_secs_f64();
    let shown = record.lock().unwrap().count - before;
    let refreshes = (elapsed / 0.020).ceil() as u64;

    // Drawn again for the new frames, and no more often than the screen refreshes.
    assert!(shown >= 2, "drawn for the new frames: {shown}");
    assert!(
        shown <= refreshes + 1,
        "{shown} images in {refreshes} refreshes"
    );
}

/// A scene of the given width, so that a window that is shown it has a new size.
fn wide(width: f32) -> Arc<Scene> {
    Arc::new(Scene {
        size: Size::new(width, 20.0),
        scale: 1.0,
        background: Color::BLACK,
        commands: Vec::new(),
    })
}

/// Posts a frame every millisecond for `millis`, each a pixel wider than the one before when `resizing`,
/// and says how many were posted and how many were shown. It begins when two images have been shown: the first
/// frames of a software adapter or of Metal are slow, as the pipelines are made when they are first drawn with,
/// and a burst that begins with them is short of what it is measured by.
fn burst(h: &Harness, record: &Arc<Mutex<Record>>, millis: u64, resizing: bool) -> (u64, u64) {
    for step in 0..2 {
        let scene = match resizing {
            true => wide(30.0 + step as f32),
            false => bar(step as f32, red()),
        };

        h.wait(h.post(1, &scene, false));
    }

    let before = count(record);
    let started = Instant::now();
    let mut posted = 0;
    let mut last = 0;

    while started.elapsed() < Duration::from_millis(millis) {
        let scene = match resizing {
            true => wide(40.0 + posted as f32),
            false => bar((posted % 20) as f32, red()),
        };

        last = h.post(1, &scene, false);
        posted += 1;

        std::thread::sleep(Duration::from_millis(1));
    }

    h.wait(last);

    (posted, count(record) - before)
}

#[test]
fn a_window_that_is_being_resized_shows_about_one_frame_for_each_refresh_of_its_screen() {
    set_profiler(&ZONES);

    let Some(h) = start() else { return };
    let record = h.add(1);

    // 25 Hz: the pace is 1.15 / 25 s, which is more than the longest the thread holds a window back,
    // so a frame is shown about every 40 ms.
    h.mailbox.post_command(RenderCommand::SetRefreshRate {
        window: WindowId(1),
        millihertz: 25_000,
    });

    let (posted, shown) = burst(&h, &record, 600, true);

    // The wait is a zone of its own, so that a recording says how much of a resize frame it is.
    let zones = ZONES
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();

    assert!(zones.contains(&"resize pace wait"), "{zones:?}");
    // A runner that sleeps for longer than a millisecond posts fewer (76 on a macOS one): what is checked is that
    // far more are posted than shown, not how many.
    assert!(posted > 40, "only {posted} frames were posted");
    assert!(shown >= 5, "only {shown} frames were shown");
    assert!(
        shown <= 25,
        "{shown} of {posted} frames were shown in 600 ms, which is more than a screen of 25 Hz can"
    );
    assert!(
        posted >= 2 * shown,
        "{shown} of {posted} frames were shown: they were not left out while the window was held back"
    );
}

#[test]
fn a_window_that_keeps_its_size_is_not_held_back() {
    let Some(h) = start() else { return };
    let record = h.add(1);

    h.mailbox.post_command(RenderCommand::SetRefreshRate {
        window: WindowId(1),
        millihertz: 25_000,
    });

    let (posted, shown) = burst(&h, &record, 600, false);

    assert!(
        shown > 25,
        "{shown} of {posted} frames of a window of one size were shown"
    );
}

/// A scene with a scroll view, which draws tiles ahead of what it shows.
fn scrolling(width: f32) -> Arc<Scene> {
    let rect = Command::Rect(RectCommand {
        rect: Rect::new(2.0, 2.0, 30.0, 400.0),
        radii: CornerRadii::default(),
        fill: ShapeStyle::Color(red()),
        border: Color::CLEAR,
        border_width: 0.0,
    });
    let scroll = Command::Scroll(elg_render::display::Scroll {
        id: 7,
        viewport: Rect::new(0.0, 0.0, width, 40.0),
        offset: elg_geometry::Point::new(0.0, 0.0),
        children: vec![rect],
    });

    Arc::new(Scene {
        size: Size::new(width, 40.0),
        scale: 1.0,
        background: Color::BLACK,
        commands: vec![scroll],
    })
}

#[test]
fn an_exposed_frame_of_a_scroll_view_is_shown_once_and_not_again_for_each_round_of_tiles_drawn_ahead()
 {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let scene = scrolling(60.0);

    // Exposed, as every frame of a window being resized is on Wayland.
    let sequence = h.post(1, &scene, true);

    h.wait(sequence);

    // The thread draws the tiles ahead, in rounds of its own, with nothing new from the UI thread.
    std::thread::sleep(Duration::from_millis(400));

    assert_eq!(
        count(&record),
        1,
        "the same image was shown {} times for one frame",
        count(&record)
    );
}

/// A window of 100 by 100 with a scroll view whose content, 700 by 800, reaches far past it: the render thread has
/// tiles of it to draw ahead, with nothing new from the UI thread.
fn overflowing_scroll() -> Arc<Scene> {
    let rows = (0..40)
        .map(|row| {
            Command::Rect(RectCommand {
                rect: Rect::new(0.0, 20.0 * row as f32, 700.0, 16.0),
                radii: CornerRadii::default(),
                fill: ShapeStyle::Color(red()),
                border: Color::CLEAR,
                border_width: 0.0,
            })
        })
        .collect();
    let scroll = Command::Scroll(elg_render::display::Scroll {
        id: 8,
        viewport: Rect::new(0.0, 0.0, 100.0, 100.0),
        offset: elg_geometry::Point::new(0.0, 0.0),
        children: rows,
    });

    Arc::new(Scene {
        size: Size::new(100.0, 100.0),
        scale: 1.0,
        background: Color::BLACK,
        commands: vec![scroll],
    })
}

#[test]
fn an_image_held_for_the_windows_thread_is_kept_until_taken_while_tiles_are_drawn_ahead() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let scene = overflowing_scroll();
    let mut frame = WindowFrame::new(WindowId(1), (100, 100), 1.0, scene);

    frame.hand_over = true;

    let sequence = h.mailbox.post_frame(frame);

    h.wait(sequence);

    // The thread draws the tiles ahead on its own meanwhile; the image it holds is still there.
    std::thread::sleep(Duration::from_millis(300));

    let held = h.thread.take_held(WindowId(1));

    assert!(held.is_some(), "the image is held");
    assert_eq!(count(&record), 0, "not shown until presented");

    held.unwrap().present();

    assert_eq!(count(&record), 1);
    assert_eq!(h.thread.error(), None);
}

#[test]
fn removing_a_window_drops_its_held_image_before_dropping_its_presenter() {
    let Some(h) = start() else { return };
    let events: Arc<Mutex<Vec<&'static str>>> = Arc::default();

    struct DropOrder {
        events: Arc<Mutex<Vec<&'static str>>>,
    }

    struct OnDrop {
        events: Arc<Mutex<Vec<&'static str>>>,
        label: &'static str,
    }

    impl Drop for OnDrop {
        fn drop(&mut self) {
            self.events.lock().unwrap().push(self.label);
        }
    }

    impl Drop for DropOrder {
        fn drop(&mut self) {
            self.events.lock().unwrap().push("presenter_dropped");
        }
    }

    impl Presenter for DropOrder {
        fn show(
            &mut self,
            _: &GpuContext,
            _: &elg_render::gpu::Target,
            _: &[elg_render::display::PixelRect],
        ) -> elg_render::gpu::Shown {
            elg_render::gpu::Shown::Presented
        }

        fn hold(
            &mut self,
            _: &GpuContext,
            _: &elg_render::gpu::Target,
            _: &[elg_render::display::PixelRect],
        ) -> Result<elg_render::gpu::HeldImage, elg_render::gpu::Shown> {
            let guard = OnDrop {
                events: self.events.clone(),
                label: "held_dropped",
            };
            Ok(elg_render::gpu::HeldImage::new(move || {
                let _keep = guard;
            }))
        }

        fn surfaces_made(&self) -> u64 {
            1
        }
    }

    let log = events.clone();
    h.mailbox.post_command(RenderCommand::AddWindow {
        window: WindowId(7),
        make_presenter: Box::new(move |_| Ok(Box::new(DropOrder { events: log }))),
    });

    let mut frame = WindowFrame::new(WindowId(7), (16, 16), 1.0, bar(5.0, red()));
    frame.hand_over = true;
    let seq = h.mailbox.post_frame(frame);
    h.wait(seq);

    let remove_seq = h
        .mailbox
        .post_command(RenderCommand::RemoveWindow(WindowId(7)));
    h.wait(remove_seq);

    assert!(h.thread.take_held(WindowId(7)).is_none());
    assert_eq!(
        *events.lock().unwrap(),
        vec!["held_dropped", "presenter_dropped"]
    );
}

#[test]
fn set_hand_over_holds_every_frame_and_unasked_redraw_and_wakes_the_ui_thread() {
    let Some(h) = start() else { return };
    let record = h.add(1);
    let (wake, woken) = mpsc::channel();

    h.mailbox.set_results_waker(Arc::new(move || {
        let _ = wake.send(());
    }));

    // Not waiting on results: the waker must still fire whenever an image is held for the UI thread.
    let mut ignored = Vec::new();
    h.mailbox.take_results(&mut ignored, false);

    h.mailbox.post_command(RenderCommand::SetHandOver {
        window: WindowId(1),
        hand_over: true,
    });

    let source = Wakes::new();
    source.show(1, 0);

    let scene = Arc::new(Scene {
        size: Size::new(16.0, 16.0),
        scale: 1.0,
        background: Color::BLACK,
        commands: vec![Command::Video(elg_render::display::VideoCommand {
            rect: Rect::new(0.0, 0.0, 16.0, 16.0),
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            source: source.clone(),
            frame_version: 1,
            opacity: 1.0,
            content_mode: None,
        })],
    });

    // `frame.hand_over` is false, yet `SetHandOver` still holds the image for the UI thread.
    let seq = h
        .mailbox
        .post_frame(WindowFrame::new(WindowId(1), (16, 16), 1.0, scene));
    h.wait(seq);

    assert_eq!(count(&record), 0, "not presented directly by render thread");
    // The mailbox marks the sequence done before calling the waker outside its lock.
    woken
        .recv_timeout(LONG)
        .expect("UI thread woken for held image");

    // Size-filtered take rejects mismatched sizes without dropping the held image.
    assert!(
        h.thread
            .take_held_if(WindowId(1), |img| img.pixel_size() == (32, 32))
            .is_none()
    );
    let held = h
        .thread
        .take_held_if(WindowId(1), |img| {
            img.pixel_size() == (16, 16) && img.sequence() == seq
        })
        .expect("matching held image is present");
    held.present();
    assert_eq!(count(&record), 1);

    // An unasked background redraw (new video frame) must also be held and wake the UI thread.
    source.show(2, 255);

    woken
        .recv_timeout(LONG)
        .expect("UI thread woken for held unasked redraw");
    assert_eq!(
        count(&record),
        1,
        "unasked redraw not presented directly by render thread"
    );

    let redraw = h
        .thread
        .take_held_if(WindowId(1), |img| img.pixel_size() == (16, 16))
        .expect("unasked redraw image is held");
    assert_eq!(redraw.sequence(), 0, "unasked redraw carries sequence 0");
    redraw.present();
    assert_eq!(count(&record), 2);
}

#[test]
fn discarding_an_unpresented_held_image_notifies_presenter_and_shows_no_damage_frame() {
    let Some(h) = start() else { return };
    let discards = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let holds = Arc::new(std::sync::atomic::AtomicUsize::new(0));

    struct TrackingPresenter {
        discards: Arc<std::sync::atomic::AtomicUsize>,
        holds: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Presenter for TrackingPresenter {
        fn show(
            &mut self,
            _: &GpuContext,
            _: &elg_render::gpu::Target,
            _: &[elg_render::display::PixelRect],
        ) -> elg_render::gpu::Shown {
            elg_render::gpu::Shown::Presented
        }

        fn hold(
            &mut self,
            _: &GpuContext,
            _: &elg_render::gpu::Target,
            _: &[elg_render::display::PixelRect],
        ) -> Result<elg_render::gpu::HeldImage, elg_render::gpu::Shown> {
            self.holds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(elg_render::gpu::HeldImage::new(|| {}))
        }

        fn discarded_held(&mut self) {
            self.discards
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }

        fn surfaces_made(&self) -> u64 {
            1
        }
    }

    let d = discards.clone();
    let c = holds.clone();
    h.mailbox.post_command(RenderCommand::AddWindow {
        window: WindowId(8),
        make_presenter: Box::new(move |_| {
            Ok(Box::new(TrackingPresenter {
                discards: d,
                holds: c,
            }))
        }),
    });
    h.mailbox.post_command(RenderCommand::SetHandOver {
        window: WindowId(8),
        hand_over: true,
    });

    let scene = bar(5.0, red());
    let seq1 = h
        .mailbox
        .post_frame(WindowFrame::new(WindowId(8), (16, 16), 1.0, scene.clone()));
    h.wait(seq1);
    assert_eq!(holds.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(discards.load(std::sync::atomic::Ordering::SeqCst), 0);

    // Leave seq1 unpresented and post an identical (no-damage) frame at the same size:
    // the render thread must notify the presenter about the discarded image and still hold a
    // replacement image so the prior unpresented pixels are not lost.
    let seq2 = h
        .mailbox
        .post_frame(WindowFrame::new(WindowId(8), (16, 16), 1.0, scene));
    h.wait(seq2);

    assert_eq!(discards.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(holds.load(std::sync::atomic::Ordering::SeqCst), 2);
    let held = h
        .thread
        .take_held_if(WindowId(8), |img| {
            img.pixel_size() == (16, 16) && img.sequence() == seq2
        })
        .expect("replacement image held for no-damage frame");
    held.present();
}

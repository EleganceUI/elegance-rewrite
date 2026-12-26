//! A real window drawn in through the surface presenter and the render thread: made hidden, shown
//! once its first frame has been presented, resized, hidden and shown, asked to close, and removed in
//! the order that keeps its handles valid.
//!
//! It is one program that runs its scenes in order, as winit makes one event loop to a process. With
//! no display it says so and ends well. The adapter must be one that can present, which under a
//! virtual X server is the CPU one: run it with `ELG_GPU_SOFTWARE=1`.

use elg_geometry::{CornerRadii, Rect, Size};
use elg_paint::{Color, ShapeStyle};
use elg_platform::windowing::WinitPlatform;
use elg_platform::{Event, Platform, WindowDesc};
use elg_render::display::{Command, RectCommand, Scene};
use elg_render::gpu::GpuOptions;
use elg_render::{FrameMailbox, FrameOutcome, RenderCommand, RenderThread, WindowFrame, WindowId};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

fn main() {
    if !elg_platform::system_has_display() {
        println!("window_smoke: no display, skipping");

        return;
    }

    match run() {
        Ok(()) => println!("window_smoke: ok"),
        Err(message) => {
            eprintln!("window_smoke: {message}");
            std::process::exit(1);
        }
    }
}

fn scene_for(pixels: (u32, u32), scale: f32, step: u32) -> Arc<Scene> {
    let (width, height) = (pixels.0 as f32 / scale, pixels.1 as f32 / scale);
    let shade = 0.2 + 0.2 * (step % 4) as f32;

    let command = Command::Rect(RectCommand {
        rect: Rect::new(5.0, 5.0, width - 10.0, height - 10.0),
        radii: CornerRadii::all(6.0),
        fill: ShapeStyle::Color(Color::new(shade, 0.4, 0.9, 1.0)),
        border: Color::CLEAR,
        border_width: 0.0,
    });

    Arc::new(Scene {
        size: Size::new(width, height),
        scale,
        background: Color::new(0.1, 0.1, 0.1, 1.0),
        commands: vec![command],
    })
}

/// Pumps the platform for `time`, keeping the events it gives.
fn pump(platform: &mut WinitPlatform, time: Duration) -> Vec<Event> {
    let end = Instant::now() + time;
    let mut events = Vec::new();

    while let Some(event) = platform.wait_event(Some(end.saturating_duration_since(Instant::now())))
    {
        events.push(event);
    }

    events
}

/// Posts a frame of the window as it is now, and says what became of it.
fn frame(
    platform: &mut WinitPlatform,
    mailbox: &FrameMailbox<RenderCommand>,
    window: elg_platform::WindowId,
    step: u32,
) -> Result<FrameOutcome, String> {
    let (pixels, scale) = {
        let window = platform.window(window).ok_or("the window is gone")?;

        (window.pixel_size(), window.scale())
    };

    let frame = WindowFrame::new(WindowId(1), pixels, scale, scene_for(pixels, scale, step));
    let sequence = mailbox.post_frame(frame);

    // The UI thread goes on serving the window system while it waits.
    let end = Instant::now() + WAIT;

    while !mailbox.wait_until_done(sequence, Duration::from_millis(20)) {
        platform.poll_event();

        if Instant::now() > end {
            return Err(format!("frame {sequence} was not done in time"));
        }
    }

    // A frame whose image could not be shown (the window system gave no image to draw into: a window that was just
    // shown again, a compositor that has not taken the one before) is done and has no answer yet: the thread
    // tries again by itself and answers then. The answer is waited for, with the window system served meanwhile.
    let answer_by = Instant::now() + WAIT;
    let mut results = Vec::new();

    loop {
        mailbox.take_results(&mut results, false);

        if let Some(result) = results.iter().find(|r| r.sequence == sequence) {
            return Ok(result.outcome);
        }

        if Instant::now() > answer_by {
            return Err(format!("frame {sequence} has no outcome"));
        }

        platform.poll_event();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits for the window to be told fullscreen, or not.
fn fullscreen_told(
    platform: &mut WinitPlatform,
    window: elg_platform::WindowId,
    fullscreen: bool,
) -> Result<(), String> {
    let end = Instant::now() + WAIT;

    while Instant::now() < end {
        for event in pump(platform, Duration::from_millis(100)) {
            if event == (Event::FullscreenChanged { window, fullscreen }) {
                return Ok(());
            }
        }
    }

    Err(format!("the window was not told fullscreen: {fullscreen}"))
}

fn expect(what: &str, got: FrameOutcome, want: FrameOutcome) -> Result<(), String> {
    if got == want {
        Ok(())
    } else {
        Err(format!("{what}: {got:?}, not {want:?}"))
    }
}

fn run() -> Result<(), String> {
    let mut platform = WinitPlatform::new().map_err(|e| e.to_string())?;

    // A second platform in the same process is refused.
    if WinitPlatform::new().is_ok() {
        return Err("a second platform was made".into());
    }

    // Making a window makes the adapter for screen readers of it, which connects to the bus of
    // them on a thread of its own: with none running that does not hold up the window.
    let making = Instant::now();
    let window = platform
        .create_window(&WindowDesc {
            title: "Elegance smoke".into(),
            size: (100.0, 60.0),
            ..WindowDesc::default()
        })
        .map_err(|e| e.to_string())?;

    println!(
        "window_smoke: the window was made in {:?}",
        making.elapsed()
    );

    if making.elapsed() > Duration::from_secs(2) {
        return Err("making the window took long".into());
    }

    // The window is made hidden.
    if platform.window(window).ok_or("no window")?.visible() {
        return Err("the window was made shown".into());
    }

    // Support for screen readers does not wait for one, where none is running: giving a tree that
    // none asked for returns at once, and nothing is told of a screen reader.
    let before = Instant::now();

    platform.update_accessibility(
        window,
        &elg_platform::AccessSnapshot {
            nodes: Vec::new(),
            focus: elg_platform::AccessSnapshot::ROOT,
        },
    );

    if before.elapsed() > Duration::from_millis(100) {
        return Err("giving a tree to no screen reader took long".into());
    }

    for event in pump(&mut platform, Duration::from_millis(50)) {
        if matches!(
            event,
            Event::AccessibilityRequested(_) | Event::AccessRequested { .. }
        ) {
            return Err(format!("{event:?} came with no screen reader"));
        }
    }

    let scale = platform.window(window).ok_or("no window")?.scale();

    let handles = platform
        .window(window)
        .ok_or("no window")?
        .handles()
        .map_err(|e| e.to_string())?;

    // SAFETY: the window is kept until the render thread has finished with it, which is until the
    // window has been removed from it and the thread has been stopped, as the end of this function
    // does in that order.
    let raw = unsafe { handles.raw_window() };

    let mailbox = Arc::new(FrameMailbox::new());

    let started = RenderThread::start(
        mailbox.clone(),
        GpuOptions::from_env(),
        Some((WindowId(1), raw)),
        false,
    );

    let thread = match started {
        Ok(thread) => thread,
        Err(error) => {
            if error.window_in_use {
                std::mem::forget(platform);
            }
            if std::env::var_os("ELG_GPU_REQUIRED").is_none() {
                println!("window_smoke: no adapter that can present, skipping: {error}");

                return Ok(());
            }

            return Err(error.to_string());
        }
    };

    // 1. The window is put on the screen unseen, its first frame is presented, and then it is shown.
    platform.window(window).ok_or("no window")?.show_unseen();
    pump(&mut platform, Duration::from_millis(300));

    expect(
        "the first frame",
        frame(&mut platform, &mailbox, window, 0)?,
        FrameOutcome::Presented,
    )?;

    platform.window(window).ok_or("no window")?.show();
    pump(&mut platform, Duration::from_millis(300));

    if !platform.window(window).ok_or("no window")?.visible() {
        return Err("the window is not shown after show".into());
    }

    // 2. Resized: the system says how big it is now, and a frame of that size is presented.
    let before = platform.window(window).ok_or("no window")?.pixel_size();

    platform
        .window(window)
        .ok_or("no window")?
        .request_size((140.0, 90.0));

    let end = Instant::now() + WAIT;
    let mut resized = None;
    let mut seen = Vec::new();

    while resized.is_none() && Instant::now() < end {
        for event in pump(&mut platform, Duration::from_millis(100)) {
            if let Event::Resized { pixel_size, .. } = event
                && pixel_size != before
            {
                resized = Some(pixel_size);
            }

            // What came, for the message of a resize that does not.
            if seen.len() < 20 {
                seen.push(format!("{event:?}"));
            }
        }
    }

    let Some(size) = resized else {
        let known = platform.window(window).ok_or("no window")?;

        return Err(format!(
            "the window was not resized to 140 by 90 points: it was {before:?} pixels and is {:?} at scale {}; the events were {seen:?}",
            known.pixel_size(),
            known.scale()
        ));
    };

    let now = platform.window(window).ok_or("no window")?.pixel_size();

    if now != size {
        return Err(format!(
            "the window says {now:?} after a resize event of {size:?}"
        ));
    }

    expect(
        "the frame after the resize",
        frame(&mut platform, &mailbox, window, 1)?,
        FrameOutcome::Presented,
    )?;

    // 3. Hidden, a frame is not drawn, and shown again it is.
    platform.window(window).ok_or("no window")?.hide();
    mailbox.post_command(RenderCommand::SetVisible {
        window: WindowId(1),
        visible: false,
    });

    expect(
        "a frame while hidden",
        frame(&mut platform, &mailbox, window, 2)?,
        FrameOutcome::Hidden,
    )?;

    platform.window(window).ok_or("no window")?.show();
    mailbox.post_command(RenderCommand::SetVisible {
        window: WindowId(1),
        visible: true,
    });

    expect(
        "a frame once shown again",
        frame(&mut platform, &mailbox, window, 3)?,
        FrameOutcome::Presented,
    )?;

    // 3b. Fullscreen is asked for and told as an event, whoever changes it, and left again.
    for want in [true, false] {
        platform
            .window(window)
            .ok_or("no window")?
            .request_fullscreen(want);

        fullscreen_told(&mut platform, window, want)?;
    }

    // 4. A request to close is told as an event, and closes nothing by itself.
    platform.window(window).ok_or("no window")?.request_close();

    let closing = pump(&mut platform, Duration::from_millis(200));

    if !closing.contains(&Event::CloseRequested(window)) {
        return Err(format!("no request to close among {closing:?}"));
    }

    // Nothing has closed: that is for the program to do.
    if platform.window(window).is_none() {
        return Err("the window closed by itself".into());
    }

    // 5. A thread wakes the loop.
    let waker = platform.waker();

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        waker();
    });

    // Whatever else the window system had to say comes first.
    let end = Instant::now() + WAIT;

    loop {
        let left = end.saturating_duration_since(Instant::now());

        match platform.wait_event(Some(left)) {
            Some(Event::Wake) => break,
            Some(_) => {}
            None => return Err("the loop was not woken".into()),
        }
    }

    // 6. The window is removed in the order that keeps its handles valid: the render thread is
    // done with the window, then the render thread stops, then the window is destroyed, then the
    // platform goes.
    let removal = mailbox.post_command(RenderCommand::RemoveWindow(WindowId(1)));

    if !mailbox.wait_until_done(removal, WAIT) {
        return Err("the window was not removed in time".into());
    }

    let errors = thread.device_errors();

    if !thread.stop() {
        return Err("the render thread did not stop".into());
    }

    // A window made asking for fullscreen is told so, and nothing is asked of it after.
    let second = platform
        .create_window(&WindowDesc {
            fullscreen: true,
            ..WindowDesc::default()
        })
        .map_err(|e| e.to_string())?;

    fullscreen_told(&mut platform, second, true)?;
    platform.destroy_window(second);

    popup_checks(&mut platform, window)?;

    // Events of the window that nobody has taken yet when it is destroyed: one resize is taken,
    // and what came with it, and a request to close, are left.
    platform
        .window(window)
        .ok_or("no window")?
        .request_size((150.0, 95.0));
    platform.wait_event(Some(WAIT));
    platform.window(window).ok_or("no window")?.request_close();

    let destroying = Instant::now();

    platform.destroy_window(window);

    println!(
        "window_smoke: the window went in {:?}",
        destroying.elapsed()
    );

    if destroying.elapsed() > Duration::from_millis(500) {
        return Err("destroying the window took long".into());
    }

    // Nothing is told of a window that is gone.
    for event in pump(&mut platform, Duration::from_millis(200)) {
        let about = match event {
            Event::Exposed(w)
            | Event::FrameDue(w)
            | Event::Moved(w)
            | Event::CloseRequested(w)
            | Event::Resized { window: w, .. }
            | Event::ScaleChanged { window: w, .. }
            | Event::FocusChanged { window: w, .. }
            | Event::VisibilityChanged { window: w, .. }
            | Event::DarkModeChanged { window: w, .. }
            | Event::ReducedMotionChanged { window: w, .. }
            | Event::TextScaleChanged { window: w, .. }
            | Event::SafeAreaInsetsChanged { window: w, .. }
            | Event::FullscreenChanged { window: w, .. }
            | Event::MaximizedChanged { window: w, .. }
            | Event::Input { window: w, .. }
            | Event::AccessibilityRequested(w)
            | Event::AccessibilityEnded(w)
            | Event::AccessRequested { window: w, .. }
            | Event::MenuChosen { window: w, .. } => Some(w),
            Event::Quit | Event::Wake | Event::OpenUrls(_) | Event::OpenFiles(_) => None,
        };

        if about == Some(window) {
            return Err(format!("{event:?} came for a window that was destroyed"));
        }
    }

    if errors != 0 {
        return Err(format!("the device reported {errors} errors"));
    }

    println!(
        "window_smoke: scale {scale}, resized to {} by {}",
        size.0, size.1
    );

    Ok(())
}

/// A popup is placed relative to its parent's content, in the parent's points, and sized in its
/// own pixels. Where popups are not supported there is nothing to check.
fn popup_checks(
    platform: &mut WinitPlatform,
    parent: elg_platform::WindowId,
) -> Result<(), String> {
    if !platform.supports_popups() {
        println!("window_smoke: this window system has no popups; none are checked");

        return Ok(());
    }

    let popup = platform
        .create_window(&WindowDesc {
            title: String::new(),
            size: (40.0, 30.0),
            popup: Some(elg_platform::PopupSpec {
                parent,
                tooltip: false,
            }),
            ..WindowDesc::default()
        })
        .map_err(|e| e.to_string())?;

    platform.set_popup_frame(popup, (12.0, 8.0, 40.0, 30.0));

    // The window system answers when the loop turns.
    for _ in 0..20 {
        pump(platform, Duration::from_millis(25));
    }

    let scale = platform.window(parent).ok_or("no parent")?.scale();
    let (px, py) = platform
        .inner_position_of(parent)
        .ok_or("no parent position")?;
    let (x, y) = platform
        .outer_position_of(popup)
        .ok_or("no popup position")?;
    let want = (
        px + (12.0 * scale).round() as i32,
        py + (8.0 * scale).round() as i32,
    );

    println!(
        "window_smoke: the popup is at {:?}, expected {:?}",
        (x, y),
        want
    );

    if (x, y) != want {
        return Err(format!("the popup is at {:?}, not {:?}", (x, y), want));
    }

    let area = platform.usable_area(parent).ok_or("no usable area")?;

    if area.2 <= 0.0 || area.3 <= 0.0 {
        return Err(format!("the usable area is empty: {area:?}"));
    }

    platform.destroy_window(popup);

    Ok(())
}

//! Integration tests for `TimelineView`, `PhaseAnimator`, `ValueKeyframeAnimator`, and
//! `ReducedMotionKey`: frame-clock progression, Material-style breathing spinner, periodic
//! 1-second clock, zero idle wakeups when paused/hidden/unmounted, and in-place updates.

mod common;

use common::environment_with_fonts;
use elg_animation::{
    Animation, ReducedMotionPolicy, TimelineCadence, TimelineSchedule, ValueTimeline,
    set_frame_time,
};
use elg_geometry::Size;
use elg_paint::{Color, ShapeStyle};
use elg_reactive::{State, flush_effects};
use elg_render::display::{Command, Layer, RectCommand};
use elg_ui::{
    CircularProgressStyle, EffectsExt, EnvironmentExt, EnvironmentValues, Frame, If, IntoView,
    Mount, PhaseAnimator, Progress, ProgressExt, Rectangle, ReducedMotionKey, ShapeExt, Text,
    TimelineView, TreeRef, ValueKeyframeAnimator, ViewExt, build_frame, when,
};
use std::cell::Cell;
use std::rc::Rc;

fn red() -> Color {
    Color::new(1.0, 0.0, 0.0, 1.0)
}

fn blue() -> Color {
    Color::new(0.0, 0.0, 1.0, 1.0)
}

fn render_frame(tree: &TreeRef, root: elg_ui::ElementId) -> Frame {
    build_frame(tree, root, Size::new(200.0, 200.0), 1.0, Color::WHITE)
}

fn mount_view(view: impl IntoView) -> (TreeRef, Mount) {
    mount_in(view, environment_with_fonts())
}

fn mount_in(view: impl IntoView, env: EnvironmentValues) -> (TreeRef, Mount) {
    let tree = TreeRef::new();
    let mount = Mount::new(&tree, &view.into_view(), env);

    (tree, mount)
}

fn first_layer(commands: &[Command]) -> &Layer {
    commands
        .iter()
        .find_map(|cmd| match cmd {
            Command::Layer(layer) => Some(layer.as_ref()),
            _ => None,
        })
        .expect("expected a Layer command")
}

fn first_rect(commands: &[Command]) -> &RectCommand {
    commands
        .iter()
        .find_map(|cmd| match cmd {
            Command::Rect(rect) => Some(rect),
            _ => None,
        })
        .expect("expected a Rect command")
}

#[test]
fn timeline_view_animation_drives_material_breathing_spinner_declaratively() {
    set_frame_time(10.0);

    let builder_runs = Rc::new(Cell::new(0u32));
    let runs = builder_runs.clone();

    let spinner = TimelineView::animation(move |timeline| {
        runs.set(runs.get() + 1);

        // Rotating + continuously varying progress arc without Canvas or request_frame().
        Progress::new(move || {
            let wave = (timeline.elapsed() * std::f64::consts::TAU / 2.0).sin();

            0.15 + 0.6 * ((wave + 1.0) * 0.5) as f32
        })
        .into_view()
        .progress_style(CircularProgressStyle::new().size(32.0).line_width(3.0))
        .rotation_effect(move || (timeline.elapsed() * 180.0) as f32 % 360.0)
    });
    let (tree, mount) = mount_view(spinner);

    let frame0 = render_frame(&tree, mount.root());
    assert!(frame0.animating);
    assert_eq!(frame0.wake_at, None);

    // At t = 10.5 (elapsed = 0.5s): rotation = 90 deg, wave = sin(pi/2) = 1.0 -> sweep = 0.75.
    set_frame_time(10.5);
    let frame1 = render_frame(&tree, mount.root());
    assert!(frame1.animating);

    let layer1 = first_layer(&frame1.scene.commands);
    let rot1 = layer1.transform.expect("spinner rotation transform");
    assert!(
        (rot1.b - 90.0_f32.to_radians().sin()).abs() < 1e-3,
        "expected 90 deg rotation, got {rot1:?}"
    );
    let arc1 = match &layer1.children[1] {
        Command::Path(path) => path.bounds,
        other => panic!("expected spinner arc path, got {other:?}"),
    };

    // At t = 11.5 (elapsed = 1.5s): rotation = 270 deg, wave = sin(3pi/2) = -1.0 -> sweep = 0.15.
    set_frame_time(11.5);
    let frame2 = render_frame(&tree, mount.root());
    assert!(frame2.animating);

    let layer2 = first_layer(&frame2.scene.commands);
    let rot2 = layer2.transform.expect("spinner rotation transform");
    assert!(
        (rot2.b - 270.0_f32.to_radians().sin()).abs() < 1e-3,
        "expected 270 deg rotation, got {rot2:?}"
    );
    let arc2 = match &layer2.children[1] {
        Command::Path(path) => path.bounds,
        other => panic!("expected spinner arc path, got {other:?}"),
    };

    assert!(
        arc1.width > arc2.width + 4.0 || arc1.height > arc2.height + 4.0,
        "breathing arc should change size between peak (0.75) and trough (0.15): {arc1:?} vs {arc2:?}"
    );
    // Fine-grained reactive closure ran only once; zero view rebuilds across frames.
    assert_eq!(builder_runs.get(), 1);

    set_frame_time(0.0);
}

#[test]
fn timeline_view_periodic_clock_ticks_once_per_second_with_no_60hz_wakeups() {
    set_frame_time(100.0);

    let displayed = Rc::new(std::cell::RefCell::new(String::new()));
    let seen = displayed.clone();

    let clock = TimelineView::periodic(1.0, move |timeline| {
        let seen = seen.clone();

        Text::new(move || {
            let secs = timeline.elapsed().floor() as u64;
            let text = format!("{:02}:{:02}", secs / 60, secs % 60);

            *seen.borrow_mut() = text.clone();

            text
        })
    });
    let (tree, mount) = mount_view(clock);

    // Frame 0 at t = 100.0: not animating, wakes at 101.0.
    let f0 = render_frame(&tree, mount.root());
    assert!(!f0.animating);
    assert_eq!(f0.wake_at, Some(101.0));
    assert_eq!(*displayed.borrow(), "00:00");

    // Unrelated frame at t = 100.4 does not advance the clock or wake early.
    set_frame_time(100.4);
    let f_mid = render_frame(&tree, mount.root());
    assert!(!f_mid.animating);
    assert_eq!(f_mid.wake_at, Some(101.0));
    assert_eq!(*displayed.borrow(), "00:00");

    // Scheduled tick at t = 101.0 updates text to 00:01 and schedules wake at 102.0.
    set_frame_time(101.0);
    let f1 = render_frame(&tree, mount.root());
    assert!(!f1.animating);
    assert_eq!(f1.wake_at, Some(102.0));
    assert_eq!(*displayed.borrow(), "00:01");

    // Tick at t = 102.0 updates text to 00:02 and schedules wake at 103.0.
    set_frame_time(102.0);
    let f2 = render_frame(&tree, mount.root());
    assert!(!f2.animating);
    assert_eq!(f2.wake_at, Some(103.0));
    assert_eq!(*displayed.borrow(), "00:02");

    set_frame_time(0.0);
}

#[test]
fn timeline_view_stops_waking_immediately_when_paused_hidden_or_unmounted() {
    set_frame_time(5.0);

    let paused = State::new(false);
    let visible = State::new(true);
    let mounted_flag = State::new(true);
    let last_elapsed = Rc::new(Cell::new(-1.0_f64));
    let last_cadence = Rc::new(Cell::new(TimelineCadence::Live));
    let seen_elapsed = last_elapsed.clone();
    let seen_cadence = last_cadence.clone();

    let view = If::new(
        mounted_flag,
        when(
            visible,
            TimelineView::animation(move |timeline| {
                let seen_elapsed = seen_elapsed.clone();
                let seen_cadence = seen_cadence.clone();

                Rectangle.fill(red()).frame(20.0, 20.0).opacity(move || {
                    seen_elapsed.set(timeline.elapsed());
                    seen_cadence.set(timeline.cadence());
                    1.0
                })
            })
            .paused(paused),
        ),
    );
    let (tree, mount) = mount_view(view);

    // Active: animating is true.
    let f0 = render_frame(&tree, mount.root());
    assert!(f0.animating);
    assert_eq!(f0.wake_at, None);

    set_frame_time(5.5);
    let f1 = render_frame(&tree, mount.root());
    assert!(f1.animating);
    assert!((last_elapsed.get() - 0.5).abs() < 1e-6);

    // 1) Pause via Prop<bool>: zero idle wakeups immediately.
    paused.set(true);
    flush_effects();

    let f_paused = render_frame(&tree, mount.root());
    assert!(!f_paused.animating);
    assert_eq!(f_paused.wake_at, None);
    assert_eq!(last_cadence.get(), TimelineCadence::Paused);

    // Time passes while paused: elapsed stays frozen at 0.5.
    set_frame_time(15.0);
    let f_still_paused = render_frame(&tree, mount.root());
    assert!(!f_still_paused.animating);
    assert_eq!(f_still_paused.wake_at, None);
    assert!((last_elapsed.get() - 0.5).abs() < 1e-6);

    // Resume at t = 15.0: elapsed does not jump, resumes from 0.5.
    paused.set(false);
    flush_effects();

    let f_resumed = render_frame(&tree, mount.root());
    assert!(f_resumed.animating);
    assert!((last_elapsed.get() - 0.5).abs() < 1e-6);

    set_frame_time(15.25);
    let _ = render_frame(&tree, mount.root());
    assert!((last_elapsed.get() - 0.75).abs() < 1e-6);

    // 2) Hide via `when(false, ...)`: zero idle wakeups immediately.
    visible.set(false);
    flush_effects();

    let f_hidden = render_frame(&tree, mount.root());
    assert!(!f_hidden.animating);
    assert_eq!(f_hidden.wake_at, None);

    // Time passes while hidden: no ticks fire and elapsed stays at 0.75.
    set_frame_time(25.0);
    let f_still_hidden = render_frame(&tree, mount.root());
    assert!(!f_still_hidden.animating);
    assert_eq!(f_still_hidden.wake_at, None);
    assert!((last_elapsed.get() - 0.75).abs() < 1e-6);

    // Unhide: resumes cleanly without jump.
    visible.set(true);
    flush_effects();
    let f_unhidden = render_frame(&tree, mount.root());
    assert!(f_unhidden.animating);

    set_frame_time(25.25);
    let _ = render_frame(&tree, mount.root());
    assert!((last_elapsed.get() - 1.0).abs() < 1e-6);

    // 3) Unmount via `If`: zero idle wakeups and no further ticks.
    mounted_flag.set(false);
    flush_effects();

    set_frame_time(30.0);
    let f_unmounted = render_frame(&tree, mount.root());
    assert!(!f_unmounted.animating);
    assert_eq!(f_unmounted.wake_at, None);
    assert!((last_elapsed.get() - 1.0).abs() < 1e-6);

    set_frame_time(0.0);
}

#[test]
fn timeline_view_respects_reduced_motion_environment_key() {
    set_frame_time(0.0);

    let reduced = State::new(true);
    let anim_view = TimelineView::animation(|timeline| {
        Rectangle
            .fill(red())
            .frame(20.0, 20.0)
            .opacity(move || (timeline.elapsed() as f32).clamp(0.1, 1.0))
    })
    .into_view()
    .environment::<ReducedMotionKey>(reduced);

    let (tree, mount) = mount_view(anim_view);

    // Under reduced motion with default PauseAnimation, animation schedule is idle.
    let f0 = render_frame(&tree, mount.root());
    assert!(!f0.animating);
    assert_eq!(f0.wake_at, None);

    // Turning reduced motion off resumes animation immediately.
    reduced.set(false);
    flush_effects();

    let f1 = render_frame(&tree, mount.root());
    assert!(f1.animating);

    // Periodic schedule keeps running under default PauseAnimation, and respects Periodic fallback.
    let mut env = environment_with_fonts();
    env.set::<ReducedMotionKey>(true);

    let fallback = TimelineView::new(
        TimelineSchedule::animation().reduced_motion(ReducedMotionPolicy::Periodic(0.5)),
        |timeline| {
            Rectangle
                .fill(red())
                .frame(20.0, 20.0)
                .opacity(move || 0.2 + 0.1 * timeline.tick() as f32)
        },
    );
    let (tree2, mount2) = mount_in(fallback, env);

    let f_slow = render_frame(&tree2, mount2.root());
    assert!(!f_slow.animating);
    assert_eq!(f_slow.wake_at, Some(0.5));

    set_frame_time(0.0);
}

#[test]
fn timeline_view_eager_builder_updates_in_place_and_keeps_state() {
    set_frame_time(0.0);

    let seen_kept = Rc::new(Cell::new(0u32));
    let kept_out = seen_kept.clone();

    let view = TimelineView::periodic(1.0, move |timeline| {
        // Eager read of `timeline.tick()` subscribes the builder itself.
        let tick = timeline.tick();
        let kept = State::new(42u32);

        if tick == 0 {
            kept.set(99);
        }

        kept_out.set(kept.peek());

        Rectangle
            .fill(if tick % 2 == 0 { red() } else { blue() })
            .frame(20.0, 20.0)
    });
    let (tree, mount) = mount_view(view);

    let f0 = render_frame(&tree, mount.root());
    assert_eq!(
        first_rect(&f0.scene.commands).fill,
        ShapeStyle::Color(red())
    );
    assert_eq!(seen_kept.get(), 99);

    let shape_id_before = tree.children(mount.root())[0];

    set_frame_time(1.0);
    let f1 = render_frame(&tree, mount.root());
    assert_eq!(
        first_rect(&f1.scene.commands).fill,
        ShapeStyle::Color(blue())
    );
    // Element was updated in place and kept state survived across ticks.
    assert_eq!(tree.children(mount.root())[0], shape_id_before);
    assert_eq!(seen_kept.get(), 99);

    set_frame_time(0.0);
}

#[test]
fn phase_animator_cycles_smoothly_with_animation_and_respects_pause_and_trigger() {
    set_frame_time(0.0);

    // 1) Continuous cycling with linear 1.0s animation between 0.2 and 1.0 opacity.
    let paused = State::new(false);
    let pulsing = PhaseAnimator::new([0.2_f32, 1.0_f32], |opacity| {
        Rectangle.fill(red()).frame(30.0, 30.0).opacity(opacity)
    })
    .animation(Animation::linear(1.0))
    .paused(paused);
    let (tree, mount) = mount_view(pulsing);

    // Frame 0 at t = 0.0: starts transitioning 0.2 -> 1.0; opacity is 0.2 at t = 0.0.
    let f0 = render_frame(&tree, mount.root());
    assert!(f0.animating);
    assert_eq!(f0.wake_at, Some(1.0));

    // Halfway through leg 1 (t = 0.5): opacity is 0.6.
    set_frame_time(0.5);
    let f1 = render_frame(&tree, mount.root());
    if let ShapeStyle::Color(color) = first_rect(&f1.scene.commands).fill {
        assert!(
            (color.a - 0.6).abs() < 1e-2,
            "expected ~0.6, got {}",
            color.a
        );
    } else {
        panic!("expected color fill");
    }

    // At t = 1.0: reaches 1.0 and starts leg 2 back to 0.2.
    set_frame_time(1.0);
    let f2 = render_frame(&tree, mount.root());
    assert_eq!(f2.wake_at, Some(2.0));
    if let ShapeStyle::Color(color) = first_rect(&f2.scene.commands).fill {
        assert!(
            (color.a - 1.0).abs() < 1e-2,
            "expected ~1.0, got {}",
            color.a
        );
    } else {
        panic!("expected color fill");
    }

    // At t = 1.5: halfway back to 0.2 -> 0.6.
    set_frame_time(1.5);
    let f3 = render_frame(&tree, mount.root());
    if let ShapeStyle::Color(color) = first_rect(&f3.scene.commands).fill {
        assert!(
            (color.a - 0.6).abs() < 1e-2,
            "expected ~0.6, got {}",
            color.a
        );
    } else {
        panic!("expected color fill");
    }

    // 2) Triggered mode: stays idle until trigger changes, then completes and stops waking.
    set_frame_time(10.0);
    let trigger = State::new(0i32);
    let triggered = PhaseAnimator::new([0.0_f32, 40.0_f32, 0.0_f32], |dx| {
        Rectangle.fill(red()).frame(20.0, 20.0).offset(dx, 0.0)
    })
    .trigger(trigger)
    .animation(Animation::linear(0.5));
    let (tree2, mount2) = mount_view(triggered);

    let idle = render_frame(&tree2, mount2.root());
    assert!(!idle.animating);
    assert_eq!(idle.wake_at, None);

    trigger.set(1);
    flush_effects();

    // First frame after trigger starts moving 0 -> 40.
    let started = render_frame(&tree2, mount2.root());
    assert!(started.animating);
    assert_eq!(started.wake_at, Some(10.5));

    set_frame_time(10.25);
    let mid = render_frame(&tree2, mount2.root());
    let rect_mid = first_rect(&mid.scene.commands).rect;
    // Centered in 200x200 window: base x = 90.0; offset = +20.0 -> x = 110.0.
    assert!(
        (rect_mid.x - 110.0).abs() < 1e-2,
        "expected x ~110, got {}",
        rect_mid.x
    );

    // Step through remaining phases: 10.5 (40 -> 0), 11.0 (0 -> 0 final cycle completion).
    set_frame_time(10.5);
    let _ = render_frame(&tree2, mount2.root());
    set_frame_time(11.0);
    let _ = render_frame(&tree2, mount2.root());
    set_frame_time(12.0);
    let done = render_frame(&tree2, mount2.root());
    assert!(!done.animating);
    assert_eq!(done.wake_at, None);

    set_frame_time(0.0);
}

#[test]
fn value_keyframe_animator_drives_arbitrary_interpolatable_values_and_stops_when_done() {
    set_frame_time(0.0);

    // Animate a Color across a multi-segment ValueTimeline (non-layer property).
    let color_timeline = ValueTimeline::new(red())
        .linear(blue(), 1.0)
        .linear(red(), 1.0);
    let paused = State::new(false);
    let view = ValueKeyframeAnimator::new(color_timeline, |color| {
        Rectangle.fill(color).frame(40.0, 40.0)
    })
    .paused(paused);
    let (tree, mount) = mount_view(view);

    let f0 = render_frame(&tree, mount.root());
    assert!(f0.animating);
    assert_eq!(
        first_rect(&f0.scene.commands).fill,
        ShapeStyle::Color(red())
    );

    // At t = 0.5: halfway between red and blue.
    set_frame_time(0.5);
    let f1 = render_frame(&tree, mount.root());
    assert!(f1.animating);
    if let ShapeStyle::Color(c) = first_rect(&f1.scene.commands).fill {
        assert!(
            (c.r - 0.5).abs() < 1e-2 && (c.b - 0.5).abs() < 1e-2,
            "{c:?}"
        );
    } else {
        panic!("expected color fill");
    }

    // Pause at t = 0.5: stops waking immediately, no jump on resume.
    paused.set(true);
    flush_effects();
    let f_paused = render_frame(&tree, mount.root());
    assert!(!f_paused.animating);
    assert_eq!(f_paused.wake_at, None);

    set_frame_time(5.0);
    paused.set(false);
    flush_effects();
    let f_resumed = render_frame(&tree, mount.root());
    assert!(f_resumed.animating);

    // Advance 0.5s after resume (total active elapsed = 1.0s): reaches blue.
    set_frame_time(5.5);
    let f_blue = render_frame(&tree, mount.root());
    assert!(f_blue.animating);
    assert_eq!(
        first_rect(&f_blue.scene.commands).fill,
        ShapeStyle::Color(blue())
    );

    // Advance another 1.0s (total elapsed = 2.0s): finishes at red and stops waking.
    set_frame_time(6.5);
    let f_done = render_frame(&tree, mount.root());
    assert!(!f_done.animating);
    assert_eq!(f_done.wake_at, None);
    assert_eq!(
        first_rect(&f_done.scene.commands).fill,
        ShapeStyle::Color(red())
    );

    set_frame_time(0.0);
}

#[test]
fn phase_animator_empty_and_single_phase_never_panic_or_wake() {
    set_frame_time(0.0);

    let empty: PhaseAnimator<f32> =
        PhaseAnimator::new(Vec::<f32>::new(), |v| Rectangle.fill(red()).opacity(v));
    let (tree_empty, mount_empty) = mount_view(empty);
    let f_empty = render_frame(&tree_empty, mount_empty.root());
    assert!(!f_empty.animating);
    assert_eq!(f_empty.wake_at, None);

    let single = PhaseAnimator::new([0.5_f32], |v| {
        Rectangle.fill(red()).frame(20.0, 20.0).opacity(v)
    });
    let (tree_single, mount_single) = mount_view(single);
    let f_single = render_frame(&tree_single, mount_single.root());
    assert!(!f_single.animating);
    assert_eq!(f_single.wake_at, None);

    set_frame_time(0.0);
}

//! End-to-end `elg!` DSL tests for `TimelineView`, `PhaseAnimator`, `ValueKeyframeAnimator`,
//! `CircularProgressStyle` sweep/period configuration, and reactive `Signal` interpolation.

use eleganceui::prelude::*;

#[test]
fn timeline_phase_and_value_keyframe_animators_work_in_elg_dsl() {
    set_frame_time(0.0);

    let paused = State::new(false);
    let sweep_timeline = ValueTimeline::new(0.15_f32)
        .cubic(0.75, 0.75)
        .cubic(0.15, 0.75);

    let view = elg! {
        VStack(spacing: 12) {
            // Periodic 1-second clock with dot shorthand policy.
            TimelineView(TimelineSchedule::periodic(1.0), paused: paused, reduced_motion: .pause_all) { timeline in
                Text(move || format!("{}s", timeline.elapsed().floor() as u64))
            }

            // Declarative breathing spinner with ValueKeyframeAnimator + CircularProgressStyle.
            ValueKeyframeAnimator(sweep_timeline, repeating: true) { sweep in
                Progress(sweep)
                    .progress_style(CircularProgressStyle::new().size(28).line_width(3))
            }

            // Indeterminate spinner with custom sweep and period.
            Progress()
                .progress_style(CircularProgressStyle::new().sweep(0.4).period(1.5))

            // Multi-phase opacity pulse with Signal interpolation in Text.
            PhaseAnimator([0.3_f32, 1.0_f32], animation: .linear, dwell: 0.1) { level in
                VStack {
                    Text("{level}")
                    Circle()
                        .fill(.accent)
                        .frame(20, 20)
                        .opacity(level)
                }
            }
        }
    }
    .into_view();

    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &view, EnvironmentValues::new());

    let f0 = build_frame(
        &tree,
        mounted.root(),
        Size::new(300.0, 300.0),
        1.0,
        Color::WHITE,
    );
    assert!(f0.animating);
    assert!(!f0.scene.commands.is_empty());

    set_frame_time(0.5);
    let f1 = build_frame(
        &tree,
        mounted.root(),
        Size::new(300.0, 300.0),
        1.0,
        Color::WHITE,
    );
    assert!(f1.animating);

    set_frame_time(0.0);
}

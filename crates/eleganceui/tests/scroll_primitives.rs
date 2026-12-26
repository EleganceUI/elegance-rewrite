//! DSL and dot-shorthand coverage for scroll snapping, sticky section headers, and axis-locked drags.

use eleganceui::prelude::*;

#[test]
fn scroll_snap_section_and_drag_axis_work_with_elg_dsl_and_dot_shorthands() {
    let pos = ScrollPosition::new();
    let _paging = elg! {
        ScrollView(axes: .horizontal, snap_behavior: .paging, position: pos.clone()) {
            HStack(spacing: 0) {
                Rectangle().frame(200, 120)
                Rectangle().frame(200, 120)
            }
        }
    };

    let _aligned = elg! {
        ScrollView(snap_behavior: .view_aligned) {
            VStack(spacing: 8) {
                Section(header: Text("Group A"), pinned_header: true) {
                    Text("Row 1").scroll_target()
                    Text("Row 2").scroll_target()
                }
            }
        }
    };

    let _drag_h = DragGesture::new().axis(DragAxis::Horizontal);
    let _drag_dot = elg! {
        Rectangle()
            .frame(100, 50)
            .recognize(DragGesture::new().axis(.horizontal))
    };

    let _ = ScrollPhase::Idle;
    let _ = ScrollPhase::Dragging;
    let _ = ScrollPhase::Coasting;
    let _ = ScrollPhase::Bouncing;
    let _ = ScrollSnapBehavior::None;
    let _ = ScrollSnapBehavior::Paging;
    let _ = ScrollSnapBehavior::ViewAligned;
}

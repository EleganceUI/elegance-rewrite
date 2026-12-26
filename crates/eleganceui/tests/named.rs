//! Modifiers with named arguments: each form that the DSL has compiles, which is what makes a
//! missing `_with` method or a setter of an option fail here and not in an app.

use eleganceui::prelude::*;
use elg_geometry::{Point, ProposedSize};
use elg_ui::{EnvironmentValues, LongPressGesture, Mount, TreeRef};
use std::collections::BTreeSet;

fn laid_out(view: View) -> elg_geometry::Rect {
    let tree = TreeRef::new();
    let mount = Mount::new(&tree, &view, EnvironmentValues::new());
    let proposal = ProposedSize {
        width: Some(200.0),
        height: Some(200.0),
    };

    tree.place_settled(mount.root(), Point::default(), proposal);

    tree.frame(mount.root()).expect("it is placed")
}

#[test]
fn modifiers_take_their_options_by_name_and_the_options_take_effect() {
    let view = elg! {
        Rectangle()
            .fill(.accent)
            .frame(width: 50, height: 20, alignment: .leading)
            .on_click(move |_| {}, count: 2)
            .recognize(LongPressGesture::new(|| {}), simultaneous: true)
    };

    let frame = laid_out(view.into_view());

    assert_eq!((frame.width, frame.height), (50.0, 20.0));
}

#[test]
fn a_selection_takes_what_to_do_on_activation_by_name() {
    let chosen = State::new(None::<i32>);
    let view = elg! {
        VStack {
            ForEach(vec![1, 2, 3], id: |item| *item) { _item in
                Text("row")
            }
        }
        .selection(chosen, on_activate: move |_key: &i32| {})
    };

    let _ = view.into_view();
    let _: BTreeSet<i32> = BTreeSet::new();
}

#[test]
fn tooltips_popovers_and_floating_content_take_their_options_by_name() {
    use elg_ui::{FloatingBoundary, FloatingEdge};

    let shown = State::new(false);
    let view = elg! {
        VStack {
            Text("hover").tooltip("a hint", delay: 0.2, edge: FloatingEdge::Top, spacing: 8.0)
            Text("open").popover(shown, move || elg! { Text("in a popover") }.into_view(), padded: false)
            Text("float").floating(
                shown,
                move || elg! { Text("floating") }.into_view(),
                boundary: FloatingBoundary::Window,
                offset: Point::new(4.0, 2.0)
            )
        }
    };

    let _ = view.into_view();
}

#[test]
fn focus_modifiers_take_their_options_by_name() {
    let open = State::new(false);
    let visible = State::new(false);
    let handle = FocusHandle::new();
    let view = elg! {
        VStack {
            Rectangle()
                .fill(.accent)
                .frame(width: 40, height: 20)
                .focusable(true)
                .focus_visible(visible)
                .focus_ring(color: Color::rgb(1.0, 0.0, 0.0), width: 3.0, offset: 2.0, corner_radius: 6.0)
        }
        .focus_scope(trap: open, auto_focus: true, restore_focus: true, handle: handle.clone())
        .focus_trap(open, auto_focus: false, restore_focus: true, handle: handle)
    };

    let _ = view.into_view();
}

#[test]
fn a_frame_takes_ranges_by_name_and_fills_what_it_is_offered() {
    let view = elg! {
        Rectangle().fill(.accent).frame(max_width: .infinity, height: 20)
    };

    let frame = laid_out(view.into_view());

    assert_eq!((frame.width, frame.height), (200.0, 20.0));
}

#[test]
fn padding_shadows_aspect_ratios_and_decorations_take_their_parts_by_name() {
    let padded = elg! {
        Rectangle().frame(20, 10).padding(top: 8, horizontal: 12)
    };
    let ratio = elg! {
        Rectangle().aspect_ratio(ratio: 2, mode: .fit)
    };
    let decorated = elg! {
        Rectangle()
            .frame(40, 40)
            .shadow(radius: 4, y: 2, spread: 1)
            .background_view(elg! { Rectangle().fill(.accent) }, alignment: .top)
            .overlay(elg! { Rectangle().fill(.danger) }, alignment: .bottom)
    };

    // Top 8, no bottom; 12 on both sides.
    let frame = laid_out(padded.into_view());

    assert_eq!((frame.width, frame.height), (44.0, 18.0));

    // Offered 200 by 200, the widest that fits at two to one.
    let frame = laid_out(ratio.into_view());

    assert_eq!((frame.width, frame.height), (200.0, 100.0));

    let frame = laid_out(decorated.into_view());

    assert_eq!((frame.width, frame.height), (40.0, 40.0));
}

#[test]
fn the_same_modifier_twice_in_a_chain_can_take_shorthands_both_times() {
    let view = elg! {
        Text("a").foreground_style(.accent).foreground_style(.danger).font(.headline).font(.title)
    };

    let _ = view.into_view();
}

#[test]
fn the_prelude_and_the_crate_root_name_the_types_of_the_layers() {
    // What a view is written with, from one import.
    let size = Size::new(10.0, 20.0);
    let rect = Rect::new(0.0, 0.0, size.width, size.height);
    let at = Point::new(1.0, 2.0);
    let proposal = ProposedSize::default();
    let colour = Color::WHITE;
    let theme = ThemeColor::Accent;
    let alignment = Alignment::TOP_LEADING;
    let phase = GesturePhase::Began;
    let state = State::new(0);
    let computed = Computed::new(move || state.get() + 1);

    assert_eq!(
        (rect.width, at.x, proposal.width, computed.get()),
        (10.0, 1.0, None, 1)
    );
    assert_eq!(eleganceui::Size::new(1.0, 1.0), Size::new(1.0, 1.0));

    let _ = (colour, theme, alignment, phase);
}

#[test]
fn shorthand_names_are_the_values_they_stand_for() {
    use eleganceui::dot::{Dot, chars::*};

    let letter: Key = Dot::<(a,)>::NEW.into();
    let enter: Key = Dot::<(e, n, t, e, r)>::NEW.into();
    let multiply: BlendMode = Dot::<(m, u, l, t, i, p, l, y)>::NEW.into();

    assert_eq!(letter, Key::Letter('A'));
    assert_eq!(enter, Key::Enter);
    assert_eq!(multiply, BlendMode::Multiply);
}

#[test]
fn shape_trim_stroke_presets_borders_and_outlines_work_in_elg() {
    let phase = State::new(0.0_f32);
    let progress = State::new(0.75_f32);
    let gradient = LinearGradient {
        stops: Stops::evenly(&[Color::WHITE, Color::BLACK]),
        start: UnitPoint::LEADING,
        end: UnitPoint::TRAILING,
    };

    let view = elg! {
        VStack(spacing: 8) {
            Circle()
                .trim(0.0, 5.0 / 6.0)
                .stroke_styled(.accent, StrokeStyle::solid(4.0).cap(.round).join(.round))
                .frame(width: 40, height: 40)
            Circle()
                .trim(0.0, progress)
                .fill(.surface)
                .stroke(gradient.clone(), 6, alignment: .outside, paint_order: .below_fill, cap: .round)
                .frame(width: 40, height: 40)
            Rectangle()
                .stroke_border_styled(.outline, StrokeStyle::dotted(2.0, 4.0))
                .frame(width: 40, height: 20)
            Text("Card")
                .border(.accent, 2, shape: RoundedRectangle(8), dash: [6.0, 4.0], dash_phase: phase, cap: .round)
                .outline(gradient, 2, offset: 4, corner_radius: 8, dash: [6.0, 4.0], dash_phase: phase)
        }
    };

    let frame = laid_out(view.into_view());
    assert!(frame.width > 0.0 && frame.height > 0.0);
}

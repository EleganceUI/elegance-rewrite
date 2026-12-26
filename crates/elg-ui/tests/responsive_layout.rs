//! Responsive layout and logical geometry primitives: reactive frames, coordinate spaces,
//! `on_geometry_change`, `GeometryReader`, container-relative sizing, `ViewThatFits`, and
//! per-corner / reactive corner radii.

mod common;

use common::{Window, square};
use elg_animation::{
    Animation, LayoutAnimationScope, set_frame_time, take_flush_animation, with_animation,
};
use elg_geometry::{Alignment, CornerRadii, Point, ProposedSize, Rect, Size};
use elg_paint::Color;
use elg_reactive::{State, flush_effects};
use elg_render::display::Command;
use elg_ui::{
    Component, CoordinateSpace, EffectsExt, EnvironmentValues, GeometryExt, GeometryReader, HStack,
    IntoView, LayoutAxes, Mount, Rectangle, ScrollAxes, ScrollPosition, ScrollView, ShapeExt, Text,
    TreeRef, VStack, ViewExt, ViewThatFits, build_accessibility_tree,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn step_animated_frame(window: &mut Window) {
    window.frame();

    let scope = LayoutAnimationScope::new(take_flush_animation());

    window.relayout();
    drop(scope);
    elg_reactive::end_update();
}

#[test]
fn reactive_single_axis_frame_updates_layout_in_place_without_remounting_child() {
    let expanded = State::new(false);
    let mounts = Rc::new(Cell::new(0_u32));
    let child_state_handle: Rc<RefCell<Option<State<i32>>>> = Rc::new(RefCell::new(None));

    struct TrackedChild {
        mounts: Rc<Cell<u32>>,
        slot: Rc<RefCell<Option<State<i32>>>>,
    }

    impl Component for TrackedChild {
        fn body(&self) -> impl IntoView {
            self.mounts.set(self.mounts.get() + 1);
            let counter = State::new(42);
            *self.slot.borrow_mut() = Some(counter);

            square()
        }
    }

    let child = TrackedChild {
        mounts: mounts.clone(),
        slot: child_state_handle.clone(),
    };
    let view = child.into_view().frame_with(move |o| {
        o.width(move || if expanded.get() { 240.0 } else { 80.0 })
            .height(40.0)
    });

    let window = Window::sized(view, 400.0, 200.0);
    let root = window.root;
    let inner_before = window.tree.children(root)[0];

    assert_eq!(mounts.get(), 1);
    assert_eq!(
        window.tree.frame(root),
        Some(Rect::new(0.0, 0.0, 80.0, 40.0))
    );

    child_state_handle.borrow().unwrap().set(99);
    expanded.set(true);
    flush_effects();
    window.relayout();

    assert_eq!(
        mounts.get(),
        1,
        "child must not remount when reactive width changes"
    );
    assert_eq!(window.tree.children(root)[0], inner_before);
    assert_eq!(child_state_handle.borrow().unwrap().get(), 99);
    assert_eq!(
        window.tree.frame(root),
        Some(Rect::new(0.0, 0.0, 240.0, 40.0))
    );
}

#[test]
fn reactive_flexible_frame_updates_bounds_and_animates_smoothly() {
    set_frame_time(50.0);

    let max_w = State::new(60.0_f32);
    let mut window = Window::sized(
        square().frame_with(move |o| o.max_width(max_w).height(30.0)),
        300.0,
        100.0,
    );

    step_animated_frame(&mut window);
    assert_eq!(window.tree.frame(window.root).unwrap().width, 60.0);

    with_animation(Animation::linear(1.0), || max_w.set(160.0));
    step_animated_frame(&mut window);

    assert_eq!(window.tree.target_frame(window.root).unwrap().width, 160.0);
    assert_eq!(window.tree.frame(window.root).unwrap().width, 60.0);

    set_frame_time(50.5);
    assert!((window.tree.frame(window.root).unwrap().width - 110.0).abs() < 0.05);

    set_frame_time(51.5);
    assert_eq!(window.tree.frame(window.root).unwrap().width, 160.0);

    set_frame_time(0.0);
}

#[test]
fn on_geometry_change_reports_local_window_and_named_spaces_across_resize_and_scroll() {
    let local_seen = Rc::new(RefCell::new(Vec::<Rect>::new()));
    let window_seen = Rc::new(RefCell::new(Vec::<Rect>::new()));
    let scroll_seen = Rc::new(RefCell::new(Vec::<Rect>::new()));
    let content_seen = Rc::new(RefCell::new(Vec::<Rect>::new()));
    let position = ScrollPosition::new();

    let (local_cb, window_cb, scroll_cb, content_cb) = (
        local_seen.clone(),
        window_seen.clone(),
        scroll_seen.clone(),
        content_seen.clone(),
    );

    let item = square()
        .frame(120.0, 40.0)
        .on_geometry_change(CoordinateSpace::Local, move |r| {
            local_cb.borrow_mut().push(r)
        })
        .on_geometry_change(CoordinateSpace::Window, move |r| {
            window_cb.borrow_mut().push(r)
        })
        .on_geometry_change("scroll", move |r| scroll_cb.borrow_mut().push(r))
        .on_geometry_change("content", move |r| content_cb.borrow_mut().push(r));

    let view = ScrollView::new(
        VStack::new()
            .spacing(0.0)
            .child(square().frame(120.0, 50.0))
            .child(item)
            .child(square().frame(120.0, 300.0))
            .coordinate_space("content"),
    )
    .position(position.clone())
    .frame(200.0, 100.0)
    .coordinate_space("scroll")
    .padding(10.0);

    let tree = TreeRef::new();
    let mount = Mount::new(&tree, &view, EnvironmentValues::new());
    let proposal = ProposedSize {
        width: Some(300.0),
        height: Some(300.0),
    };

    tree.place_settled(mount.root(), Point::default(), proposal);

    assert_eq!(
        local_seen.borrow().last().copied(),
        Some(Rect::new(0.0, 0.0, 120.0, 40.0))
    );
    // ScrollView viewport is at (10, 10) with width 200; 120pt VStack is centred across X -> x = 10 + 40 = 50.
    // Item is 50pt below the top of the VStack -> y = 10 + 50 = 60 in Window, y = 50 in "scroll" and "content".
    assert_eq!(
        window_seen.borrow().last().copied(),
        Some(Rect::new(50.0, 60.0, 120.0, 40.0))
    );
    assert_eq!(
        scroll_seen.borrow().last().copied(),
        Some(Rect::new(40.0, 50.0, 120.0, 40.0))
    );
    assert_eq!(
        content_seen.borrow().last().copied(),
        Some(Rect::new(0.0, 50.0, 120.0, 40.0))
    );

    // Scroll down by 30 points: Window and "scroll" shift up by 30, while Local and "content" stay unchanged.
    position.scroll_to_offset(Point::new(0.0, 30.0), false);
    tree.place_settled(mount.root(), Point::default(), proposal);

    assert_eq!(
        local_seen.borrow().len(),
        1,
        "local geometry did not change on scroll"
    );
    assert_eq!(
        content_seen.borrow().len(),
        1,
        "content-space geometry did not change on scroll"
    );
    assert_eq!(
        window_seen.borrow().last().copied(),
        Some(Rect::new(50.0, 30.0, 120.0, 40.0))
    );
    assert_eq!(
        scroll_seen.borrow().last().copied(),
        Some(Rect::new(40.0, 20.0, 120.0, 40.0))
    );
}

#[test]
fn on_geometry_change_of_fires_only_when_derived_breakpoint_changes() {
    let width = State::new(700.0_f32);
    let compact_events = Rc::new(RefCell::new(Vec::<bool>::new()));
    let events_in = compact_events.clone();

    let view = square()
        .frame_with(move |o| o.width(width).height(100.0))
        .on_geometry_change_of(
            |geo| geo.size().width < 500.0,
            move |is_compact| events_in.borrow_mut().push(is_compact),
        );

    let window = Window::sized(view, 800.0, 200.0);
    assert_eq!(*compact_events.borrow(), vec![false]);

    // Still >= 500: must not refire.
    width.set(550.0);
    flush_effects();
    window.relayout();
    assert_eq!(*compact_events.borrow(), vec![false]);

    // Crosses threshold below 500: fires once with true.
    width.set(420.0);
    flush_effects();
    window.relayout();
    assert_eq!(*compact_events.borrow(), vec![false, true]);
}

#[test]
fn geometry_reader_settles_on_first_pass_and_updates_reactively_without_remounting() {
    let outer_width = State::new(200.0_f32);
    let builds = Rc::new(Cell::new(0_u32));
    let builds_in = builds.clone();

    let view = GeometryReader::new(move |geo| {
        builds_in.set(builds_in.get() + 1);

        square().frame_with(move |o| o.width(move || geo.size().width * 0.5).height(20.0))
    })
    .into_view()
    .frame_with(move |o| o.width(outer_width).height(100.0));

    let window = Window::sized(view, 400.0, 200.0);
    let reader_id = window.tree.children(window.root)[0];
    let inner_frame_id = window.tree.children(reader_id)[0];

    assert_eq!(builds.get(), 1);
    assert_eq!(
        window.tree.frame(inner_frame_id),
        Some(Rect::new(0.0, 0.0, 100.0, 20.0))
    );

    outer_width.set(320.0);
    flush_effects();
    window.relayout();

    assert_eq!(
        builds.get(),
        1,
        "GeometryReader content closure must not rebuild on resize"
    );
    assert_eq!(
        window.tree.frame(inner_frame_id),
        Some(Rect::new(0.0, 0.0, 160.0, 20.0))
    );
}

#[test]
fn relative_frame_and_container_relative_frame_work_in_stacks_and_scroll_views() {
    let fraction = State::new(0.5_f32);
    let relative = square().relative_frame_with(move |o| {
        o.width(fraction)
            .height(0.25)
            .alignment(Alignment::TOP_LEADING)
    });

    let window = Window::sized(relative, 400.0, 200.0);
    assert_eq!(
        window.tree.frame(window.root),
        Some(Rect::new(0.0, 0.0, 200.0, 50.0))
    );

    fraction.set(0.75);
    flush_effects();
    window.relayout();
    assert_eq!(
        window.tree.frame(window.root),
        Some(Rect::new(0.0, 0.0, 300.0, 50.0))
    );

    // Three columns across a 320pt horizontal ScrollView with 10pt spacing -> each column is 100pt wide,
    // and a 2-column span is 210pt wide (2 * 100 + 10).
    let viewport_w = State::new(320.0_f32);
    let scroll_view = ScrollView::new(
        HStack::new()
            .spacing(10.0)
            .child(
                square()
                    .frame_with(|o| o.height(40.0))
                    .container_relative_frame_with(LayoutAxes::Horizontal, |o| {
                        o.count(3).spacing(10.0)
                    }),
            )
            .child(
                square()
                    .frame_with(|o| o.height(40.0))
                    .container_relative_frame_with(LayoutAxes::Horizontal, |o| {
                        o.count(3).span(2).spacing(10.0)
                    }),
            ),
    )
    .axes(ScrollAxes::Horizontal)
    .frame_with(move |o| o.width(viewport_w).height(80.0));

    let scroll_win = Window::sized(scroll_view, 700.0, 200.0);
    let scroll_id = scroll_win.tree.children(scroll_win.root)[0];
    let hstack_id = scroll_win.tree.children(scroll_id)[0];
    let cards = scroll_win.tree.children(hstack_id);

    assert_eq!(scroll_win.tree.frame(cards[0]).unwrap().width, 100.0);
    assert_eq!(scroll_win.tree.frame(cards[1]).unwrap().width, 210.0);

    // Resize the scroll viewport to 620pt: 3 columns with 10pt spacing -> 200pt and 410pt.
    viewport_w.set(620.0);
    flush_effects();
    scroll_win.relayout();

    assert_eq!(scroll_win.tree.frame(cards[0]).unwrap().width, 200.0);
    assert_eq!(scroll_win.tree.frame(cards[1]).unwrap().width, 410.0);
}

#[test]
fn view_that_fits_chooses_first_fitting_candidate_and_falls_back_to_last() {
    let available = State::new(350.0_f32);
    let fits = ViewThatFits::in_axes(LayoutAxes::Horizontal)
        .child(
            HStack::new()
                .spacing(0.0)
                .child(Text::new("Wide"))
                .frame(300.0, 30.0),
        )
        .child(
            HStack::new()
                .spacing(0.0)
                .child(Text::new("Medium"))
                .frame(150.0, 30.0),
        )
        .child(
            HStack::new()
                .spacing(0.0)
                .child(Text::new("Compact"))
                .frame(80.0, 30.0),
        )
        .into_view()
        .frame_with(move |o| o.width(available).height(50.0));

    let window = Window::sized(fits, 400.0, 100.0);
    let fits_id = window.tree.children(window.root)[0];
    let candidates = window.tree.children(fits_id);

    // 350pt: Wide (300pt) fits.
    assert_eq!(window.tree.frame(fits_id).unwrap().width, 300.0);
    let access_wide = build_accessibility_tree(
        &window.tree,
        window.root,
        "test",
        Size::new(400.0, 100.0),
        None,
    );
    assert!(access_wide.nodes.iter().any(|n| n.info.label == "Wide"));
    assert!(!access_wide.nodes.iter().any(|n| n.info.label == "Medium"));
    assert!(window.path_at(175.0, 25.0).contains(&candidates[0]));

    // 200pt: Wide does not fit, Medium (150pt) fits.
    available.set(200.0);
    flush_effects();
    window.relayout();
    assert_eq!(window.tree.frame(fits_id).unwrap().width, 150.0);
    let access_med = build_accessibility_tree(
        &window.tree,
        window.root,
        "test",
        Size::new(400.0, 100.0),
        None,
    );
    assert!(access_med.nodes.iter().any(|n| n.info.label == "Medium"));
    assert!(!access_med.nodes.iter().any(|n| n.info.label == "Wide"));

    // 50pt: none fit, falls back to last candidate (Compact, 80pt).
    available.set(50.0);
    flush_effects();
    window.relayout();
    assert_eq!(window.tree.frame(fits_id).unwrap().width, 80.0);
    let access_compact = build_accessibility_tree(
        &window.tree,
        window.root,
        "test",
        Size::new(400.0, 100.0),
        None,
    );
    assert!(
        access_compact
            .nodes
            .iter()
            .any(|n| n.info.label == "Compact")
    );
    assert!(
        !access_compact
            .nodes
            .iter()
            .any(|n| n.info.label == "Medium")
    );
}

#[test]
fn per_corner_and_reactive_corner_radii_clip_painting_and_hit_testing() {
    let radii = State::new(CornerRadii::new(20.0, 0.0, 0.0, 0.0));
    let view = Rectangle
        .fill(Color::new(0.2, 0.4, 0.8, 1.0))
        .frame(100.0, 100.0)
        .corner_radius(radii);

    let window = Window::sized(view, 100.0, 100.0);

    let first_clip = |win: &Window| -> CornerRadii {
        let commands = win.tree.paint(win.root, 1.0).commands;
        match &commands[0] {
            Command::Clip(clip) => clip.radii,
            other => panic!("expected clip command, got {other:?}"),
        }
    };

    assert_eq!(first_clip(&window), CornerRadii::new(20.0, 0.0, 0.0, 0.0));

    // Top-left corner (1, 1) is clipped outside radius 20, while top-right (99, 1) is sharp and hit.
    assert!(window.path_at(1.0, 1.0).is_empty());
    assert!(!window.path_at(99.0, 1.0).is_empty());

    // Reactive update switches rounding to bottom-right only.
    radii.set(CornerRadii::new(0.0, 0.0, 20.0, 0.0));
    flush_effects();

    assert_eq!(first_clip(&window), CornerRadii::new(0.0, 0.0, 20.0, 0.0));
    assert!(!window.path_at(1.0, 1.0).is_empty());
    assert!(window.path_at(99.0, 99.0).is_empty());

    // Uniform reactive f32 and named corner_radii_with also produce expected clip radii.
    let uniform = State::new(12.0_f32);
    let uniform_win = Window::sized(
        Rectangle
            .fill(Color::WHITE)
            .frame(60.0, 60.0)
            .corner_radius(uniform),
        60.0,
        60.0,
    );
    assert_eq!(first_clip(&uniform_win), CornerRadii::all(12.0));

    let sheet_win = Window::sized(
        Rectangle
            .fill(Color::WHITE)
            .frame(60.0, 60.0)
            .corner_radii_with(|o| o.top(16).bottom_right(4)),
        60.0,
        60.0,
    );
    assert_eq!(
        first_clip(&sheet_win),
        CornerRadii::new(16.0, 16.0, 4.0, 0.0)
    );
}

#[test]
fn geometry_reader_tracks_named_coordinate_space_across_scroll_offsets() {
    let position = ScrollPosition::new();
    let seen_y = Rc::new(RefCell::new(Vec::<f32>::new()));
    let seen_in = seen_y.clone();

    let view = ScrollView::new(
        VStack::new()
            .spacing(0.0)
            .child(square().frame(100.0, 60.0))
            .child(
                GeometryReader::new(move |geo| {
                    let seen = seen_in.clone();

                    square().frame(100.0, 40.0).opacity(move || {
                        seen.borrow_mut().push(geo.frame("scroller").y);

                        1.0
                    })
                })
                .into_view()
                .frame(100.0, 40.0),
            )
            .child(square().frame(100.0, 300.0)),
    )
    .position(position.clone())
    .frame(100.0, 100.0)
    .coordinate_space("scroller");

    let window = Window::sized(view, 200.0, 200.0);

    assert_eq!(seen_y.borrow().last().copied(), Some(60.0));

    position.scroll_to_offset(Point::new(0.0, 25.0), false);
    window.relayout();
    flush_effects();

    assert_eq!(seen_y.borrow().last().copied(), Some(35.0));
}

#[test]
fn view_that_fits_checks_vertical_and_both_axes() {
    let avail_h = State::new(100.0_f32);
    let view = ViewThatFits::in_axes(LayoutAxes::Vertical)
        .child(square().frame(40.0, 80.0))
        .child(square().frame(40.0, 30.0))
        .into_view()
        .frame_with(move |o| o.width(100.0).height(avail_h));

    let window = Window::sized(view, 100.0, 100.0);
    let fits_id = window.tree.children(window.root)[0];

    assert_eq!(window.tree.frame(fits_id).unwrap().height, 80.0);

    avail_h.set(50.0);
    flush_effects();
    window.relayout();

    assert_eq!(window.tree.frame(fits_id).unwrap().height, 30.0);
}

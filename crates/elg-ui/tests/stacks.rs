//! Stacks and spacers. No C++ test pins their sizes, so these are worked by hand from the C++
//! formulas, with the working in the comments; the one C++ case that involves a stack is a layout
//! that panics.

use elg_core::AppCode;
use elg_geometry::{HorizontalAlignment, Point, ProposedSize, Rect, Size, VerticalAlignment};
use elg_ui::{
    ContainerLayout, EnvironmentValues, FlexibleFrameOptions, HStack, IntoView, Layout,
    LayoutChild, Mount, Rectangle, Spacer, TreeRef, VStack, View, ViewExt, ZStack, container,
};

const INFINITY: f32 = f32::INFINITY;

fn mount(tree: &TreeRef, view: &View) -> Mount {
    Mount::new(tree, view, EnvironmentValues::new())
}

fn both(width: f32, height: f32) -> ProposedSize {
    ProposedSize {
        width: Some(width),
        height: Some(height),
    }
}

fn size_of(view: &View, proposal: ProposedSize) -> Size {
    let tree = TreeRef::new();
    let mounted = mount(&tree, view);

    tree.size_that_fits(mounted.root(), proposal)
}

/// Places the view in `proposal` and gives where each of its children that was placed went.
fn frames_of(view: &View, proposal: ProposedSize) -> Vec<Rect> {
    let tree = TreeRef::new();
    let mounted = mount(&tree, view);

    tree.place(mounted.root(), Point::default(), proposal);

    tree.children(mounted.root())
        .into_iter()
        .filter_map(|child| tree.frame(child))
        .collect()
}

fn fixed(width: f32, height: f32) -> View {
    Rectangle.frame(width, height)
}

fn at_least(width: f32) -> View {
    Rectangle.frame_flexible(FlexibleFrameOptions::default().min_width(width))
}

#[test]
fn a_vertical_stack_adds_the_heights_and_gaps_by_the_widest_child() {
    let tight = VStack::new()
        .spacing(0.0)
        .child(fixed(10.0, 20.0))
        .child(fixed(30.0, 5.0))
        .into_view();

    // Fixed children take the same whatever the offer.
    assert_eq!(
        size_of(&tight, ProposedSize::unspecified()),
        Size::new(30.0, 25.0)
    );
    assert_eq!(size_of(&tight, both(100.0, 100.0)), Size::new(30.0, 25.0));

    // With no spacing set it is the default, 8, between children.
    let spaced = VStack::new()
        .child(fixed(10.0, 20.0))
        .child(fixed(30.0, 5.0))
        .into_view();

    assert_eq!(
        size_of(&spaced, ProposedSize::unspecified()),
        Size::new(30.0, 33.0)
    );
}

#[test]
fn a_horizontal_stack_adds_the_widths_and_gaps_by_the_tallest_child() {
    let view = HStack::new()
        .spacing(2.0)
        .children([fixed(10.0, 20.0), fixed(30.0, 5.0), fixed(4.0, 8.0)])
        .into_view();

    assert_eq!(
        size_of(&view, ProposedSize::unspecified()),
        Size::new(48.0, 20.0)
    );
}

#[test]
fn an_empty_stack_has_no_size_and_an_empty_view_leaves_no_gap() {
    assert_eq!(
        size_of(&VStack::new().into_view(), both(50.0, 50.0)),
        Size::default()
    );

    // One gap, not two: the empty view takes no place.
    let view = VStack::new()
        .child(fixed(10.0, 10.0))
        .child(View::empty())
        .child(fixed(10.0, 10.0))
        .into_view();

    assert_eq!(
        size_of(&view, ProposedSize::unspecified()),
        Size::new(10.0, 28.0)
    );
    // And it is not placed itself.
    assert_eq!(frames_of(&view, ProposedSize::unspecified()).len(), 2);
}

#[test]
fn flexible_children_share_the_main_axis_equally() {
    let view = VStack::new()
        .spacing(0.0)
        .child(Rectangle)
        .child(Rectangle)
        .into_view();

    // Each can take 0 to infinity: 50 each, as wide as the offer.
    assert_eq!(size_of(&view, both(100.0, 100.0)), Size::new(100.0, 100.0));

    let frames = frames_of(&view, both(100.0, 100.0));

    assert_eq!(frames[0], Rect::new(0.0, 0.0, 100.0, 50.0));
    assert_eq!(frames[1], Rect::new(0.0, 50.0, 100.0, 50.0));
}

#[test]
fn a_spacer_takes_what_the_content_leaves_and_leaves_no_default_gap() {
    // Rectangle, spacer, rectangle in 100 by 20: no gaps next to the spacer; the rectangles
    // reserve 0 and the spacer 8; the content shares (100 - 8) / 2 = 46 each, and what is left,
    // 100 - 46 - 46 = 8, is the spacer's.
    let view = HStack::new()
        .child(Rectangle)
        .child(Spacer::new())
        .child(Rectangle)
        .into_view();
    let frames = frames_of(&view, both(100.0, 20.0));

    assert_eq!(frames[0], Rect::new(0.0, 0.0, 46.0, 20.0));
    // The spacer has no height, and is centred across the stack like the rest.
    assert_eq!(frames[1], Rect::new(46.0, 10.0, 8.0, 0.0));
    assert_eq!(frames[2], Rect::new(54.0, 0.0, 46.0, 20.0));
}

#[test]
fn a_spacer_with_less_room_than_its_minimum_keeps_its_minimum() {
    let view = HStack::new()
        .child(Rectangle)
        .child(Spacer::new())
        .child(Rectangle)
        .into_view();
    let widths = |width| {
        frames_of(&view, both(width, 20.0))
            .iter()
            .map(|frame| frame.width)
            .collect::<Vec<_>>()
    };

    // In 50: (50 - 8) / 2 = 21 for each rectangle and the 8 of the spacer.
    assert_eq!(widths(50.0), vec![21.0, 8.0, 21.0]);

    // In 4 there is less than the spacer's 8: the rectangles get nothing, and the spacer keeps
    // its minimum, so the stack is wider than it was offered.
    assert_eq!(widths(4.0), vec![0.0, 8.0, 0.0]);
    assert_eq!(size_of(&view, both(4.0, 20.0)).width, 8.0);
}

#[test]
fn a_spacer_in_a_stack_grows_along_the_axis_of_the_stack_even_inside_a_modifier() {
    let column = VStack::new()
        .child(fixed(10.0, 10.0))
        .child(Spacer::new().padding(0.0))
        .child(fixed(10.0, 10.0))
        .into_view();

    // Ideal: 10 + 0 + 8 (the spacer's own minimum) + 0 + 10, and as wide as the rectangles; and
    // offered 100 high, the spacer takes the 80 that is left.
    assert_eq!(
        size_of(&column, ProposedSize::unspecified()),
        Size::new(10.0, 28.0)
    );

    let frames = frames_of(&column, both(40.0, 100.0));

    assert_eq!(frames[1].height, 80.0);
    assert_eq!(frames[1].width, 0.0);
    assert_eq!(frames[2].y, 90.0);

    // A modifier that lays out passes on that what it holds is a spacer: no default gap next to it,
    // so 10 + 8 (the spacer's minimum) + 10, not with two gaps of 8.
    let wrapped = VStack::new()
        .child(fixed(10.0, 10.0))
        .child(Spacer::new().layout_priority(0.0))
        .child(fixed(10.0, 10.0))
        .into_view();

    assert_eq!(
        size_of(&wrapped, ProposedSize::unspecified()),
        Size::new(10.0, 28.0)
    );
}

#[test]
fn a_spacer_outside_a_stack_expands_both_ways_and_has_the_length_it_is_given() {
    let alone = Spacer::new().into_view();

    assert_eq!(
        size_of(&alone, ProposedSize::unspecified()),
        Size::new(8.0, 8.0)
    );
    assert_eq!(size_of(&alone, both(100.0, 50.0)), Size::new(100.0, 50.0));

    let none = Spacer::new().min_length(0.0).into_view();

    assert_eq!(
        size_of(&none, ProposedSize::unspecified()),
        Size::new(0.0, 0.0)
    );
    assert_eq!(size_of(&none, ProposedSize::zero()), Size::new(0.0, 0.0));

    // Not smaller than its minimum even where less is offered.
    let long = Spacer::new().min_length(30.0).into_view();

    assert_eq!(size_of(&long, both(10.0, 10.0)), Size::new(30.0, 30.0));

    // In a ZStack, which has no axis.
    let stacked = ZStack::new().child(Spacer::new()).into_view();

    assert_eq!(size_of(&stacked, both(60.0, 40.0)), Size::new(60.0, 40.0));
}

#[test]
fn the_least_flexible_children_are_sized_first() {
    // The first can take at most 30, and the second anything: in 100 the first takes 30 and the
    // second the remaining 70, where equal shares would have given 50 and 50.
    let limited = Rectangle.frame_flexible(FlexibleFrameOptions::default().max_width(30.0));

    for limited_first in [true, false] {
        let (first, second) = if limited_first {
            (limited.clone(), Rectangle.into_view())
        } else {
            (Rectangle.into_view(), limited.clone())
        };
        let view = HStack::new()
            .spacing(0.0)
            .child(first)
            .child(second)
            .into_view();
        let widths: Vec<f32> = frames_of(&view, both(100.0, 10.0))
            .iter()
            .map(|frame| frame.width)
            .collect();

        // Whichever is written first, the limited one is sized first.
        let expected = if limited_first {
            [30.0, 70.0]
        } else {
            [70.0, 30.0]
        };

        assert_eq!(widths, expected, "limited first: {limited_first}");
    }
}

#[test]
fn a_higher_layout_priority_is_given_room_first() {
    // Two children that take at least 20 and any more: in 100 they share it equally...
    let equal = HStack::new()
        .spacing(0.0)
        .child(at_least(20.0))
        .child(at_least(20.0))
        .into_view();
    let widths: Vec<f32> = frames_of(&equal, both(100.0, 10.0))
        .iter()
        .map(|f| f.width)
        .collect();

    assert_eq!(widths, vec![50.0, 50.0]);

    // ...and with a priority on the first, it takes all but the 20 kept for the other.
    let first = HStack::new()
        .spacing(0.0)
        .child(at_least(20.0).layout_priority(1.0))
        .child(at_least(20.0))
        .into_view();
    let widths: Vec<f32> = frames_of(&first, both(100.0, 10.0))
        .iter()
        .map(|f| f.width)
        .collect();

    assert_eq!(widths, vec![80.0, 20.0]);

    // The outermost modifier that sets a priority wins, and one that sets none passes it on.
    let outer = HStack::new()
        .spacing(0.0)
        .child(at_least(20.0).layout_priority(1.0).padding(0.0))
        .child(at_least(20.0))
        .into_view();
    let widths: Vec<f32> = frames_of(&outer, both(100.0, 10.0))
        .iter()
        .map(|f| f.width)
        .collect();

    assert_eq!(widths, vec![80.0, 20.0]);

    // A modifier that has no priority of its own passes on that of what it holds.
    let passed = HStack::new()
        .spacing(0.0)
        .child(
            at_least(20.0)
                .layout_priority(1.0)
                .fixed_size_axes(false, false),
        )
        .child(at_least(20.0))
        .into_view();
    let widths: Vec<f32> = frames_of(&passed, both(100.0, 10.0))
        .iter()
        .map(|f| f.width)
        .collect();

    assert_eq!(widths, vec![80.0, 20.0]);

    let lowered = HStack::new()
        .spacing(0.0)
        .child(at_least(20.0).layout_priority(1.0).layout_priority(-1.0))
        .child(at_least(20.0))
        .into_view();
    let widths: Vec<f32> = frames_of(&lowered, both(100.0, 10.0))
        .iter()
        .map(|f| f.width)
        .collect();

    assert_eq!(widths, vec![20.0, 80.0]);
}

#[test]
fn stack_children_are_aligned_across_the_stack() {
    let build = |alignment| {
        VStack::new()
            .spacing(0.0)
            .alignment(alignment)
            .child(fixed(10.0, 10.0))
            .child(fixed(30.0, 10.0))
            .into_view()
    };
    let x_of_first = |alignment| frames_of(&build(alignment), ProposedSize::unspecified())[0].x;

    assert_eq!(x_of_first(HorizontalAlignment::Leading), 0.0);
    assert_eq!(x_of_first(HorizontalAlignment::Center), 10.0);
    assert_eq!(x_of_first(HorizontalAlignment::Trailing), 20.0);

    let row = HStack::new()
        .spacing(0.0)
        .alignment(VerticalAlignment::Bottom)
        .child(fixed(10.0, 10.0))
        .child(fixed(10.0, 30.0))
        .into_view();

    assert_eq!(frames_of(&row, ProposedSize::unspecified())[0].y, 20.0);
}

#[test]
fn a_z_stack_is_the_union_of_what_is_sized_by_the_children_of_the_highest_priority() {
    // Equal priorities: each child is offered the offer, and the stack is the largest.
    let equal = ZStack::new()
        .child(fixed(10.0, 30.0))
        .child(fixed(20.0, 10.0))
        .into_view();

    assert_eq!(
        size_of(&equal, ProposedSize::unspecified()),
        Size::new(20.0, 30.0)
    );
    assert_eq!(
        size_of(&ZStack::new().into_view(), both(5.0, 5.0)),
        Size::default()
    );

    // The 50 by 50 one has the priority and sizes the stack; the 10 by 10 one is aligned in it.
    let mixed = ZStack::new()
        .child(fixed(10.0, 10.0))
        .child(Rectangle.frame(50.0, 50.0).layout_priority(1.0))
        .into_view();

    assert_eq!(
        size_of(&mixed, ProposedSize::unspecified()),
        Size::new(50.0, 50.0)
    );

    let frames = frames_of(&mixed, ProposedSize::unspecified());

    // Centred in the 50 by 50 the other one makes.
    assert_eq!(frames[0], Rect::new(20.0, 20.0, 10.0, 10.0));
    assert_eq!(frames[1], Rect::new(0.0, 0.0, 50.0, 50.0));

    // A lower priority that is larger still overflows, and the stack is the union.
    let overflowing = ZStack::new()
        .child(fixed(100.0, 100.0))
        .child(Rectangle.frame(10.0, 10.0).layout_priority(1.0))
        .into_view();

    assert_eq!(
        size_of(&overflowing, ProposedSize::unspecified()),
        Size::new(100.0, 100.0)
    );
}

/// A layout that panics when asked for its size.
struct Throwing;

impl ContainerLayout for Throwing {
    fn size_that_fits(&self, _: &mut Layout<'_>, _: ProposedSize, _: &[LayoutChild]) -> Size {
        panic!("layout");
    }

    fn place_children(&self, _: &mut Layout<'_>, _: Rect, _: ProposedSize, _: &[LayoutChild]) {}
}

#[test]
fn a_layout_that_panics_has_no_size_in_a_stack_and_is_reported_once() {
    let view = VStack::new()
        .spacing(0.0)
        .child(container(Throwing, vec![fixed(30.0, 30.0)]))
        .child(fixed(20.0, 20.0))
        .into_view();

    elg_core::begin_app_errors();

    let size = size_of(&view, both(100.0, 100.0));

    // The layout's 30 by 30 child got no space.
    assert_eq!(size.height, 20.0);

    let heard = std::cell::RefCell::new(Vec::new());

    elg_core::handle_app_errors(&mut |exception, code| {
        heard.borrow_mut().push((code, exception.message()));

        elg_core::ErrorAction::Resume
    });
    elg_core::end_app_errors();

    assert_eq!(
        *heard.borrow(),
        vec![(AppCode::Layout, "layout".to_owned())]
    );
}

#[test]
fn a_stack_inside_a_stack_is_an_ordinary_child_with_no_priority() {
    // The inner stack is 20 high and 30 wide whatever it is offered; the outer is its size plus a
    // gap and the rectangle.
    let inner = HStack::new()
        .spacing(0.0)
        .child(fixed(10.0, 20.0))
        .child(fixed(20.0, 10.0))
        .into_view();
    let outer = VStack::new()
        .child(inner)
        .child(fixed(5.0, 5.0))
        .into_view();

    assert_eq!(
        size_of(&outer, both(INFINITY, INFINITY)),
        Size::new(30.0, 33.0)
    );
}

/// A layout that panics while told to, and otherwise gives the size of its only child.
struct Breaking {
    fail: std::rc::Rc<std::cell::Cell<bool>>,
    calls: std::rc::Rc<std::cell::Cell<u32>>,
}

impl ContainerLayout for Breaking {
    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        children: &[LayoutChild],
    ) -> Size {
        self.calls.set(self.calls.get() + 1);

        assert!(!self.fail.get(), "the layout is broken");

        children[0].size_that_fits(layout, proposal)
    }

    fn place_children(&self, _: &mut Layout<'_>, _: Rect, _: ProposedSize, _: &[LayoutChild]) {}
}

#[test]
fn a_layout_that_panicked_is_not_asked_again_until_something_inside_it_changes() {
    let tree = TreeRef::new();
    let fail = std::rc::Rc::new(std::cell::Cell::new(true));
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let view = container(
        Breaking {
            fail: fail.clone(),
            calls: calls.clone(),
        },
        vec![fixed(30.0, 30.0)],
    );

    elg_core::begin_app_errors();

    let mounted = mount(&tree, &view);
    let root = mounted.root();

    assert_eq!(
        tree.size_that_fits(root, both(100.0, 100.0)),
        Size::default()
    );
    assert_eq!(tree.size_that_fits(root, both(50.0, 50.0)), Size::default());

    // The second ask did not run the layout.
    assert_eq!(calls.get(), 1);

    // Something inside changes: it is asked again, and works now.
    fail.set(false);
    tree.invalidate_layout(tree.children(root)[0]);

    assert_eq!(
        tree.size_that_fits(root, both(100.0, 100.0)),
        Size::new(30.0, 30.0)
    );
    assert_eq!(calls.get(), 2);

    elg_core::end_app_errors();
}

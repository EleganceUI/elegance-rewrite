//! Flexible frames, fixed sizes and aspect ratios. No C++ test pins their numbers; these follow
//! from the formulas of the C++ code, worked by hand in the comments.

use elg_core::{Error, ErrorKind};
use elg_geometry::{Alignment, Point, ProposedSize, Rect, Size};
use elg_ui::{
    ContentMode, ElementId, ElementKind, EnvironmentValues, FlexibleFrameOptions, IntoView, Layout,
    LowerContext, Mount, Rectangle, TreeRef, View, ViewExt, ViewNode,
};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

const INFINITY: f32 = f32::INFINITY;

fn mount(tree: &TreeRef, view: &View) -> Mount {
    Mount::new(tree, view, EnvironmentValues::new())
}

fn offer(width: Option<f32>, height: Option<f32>) -> ProposedSize {
    ProposedSize { width, height }
}

fn both(width: f32, height: f32) -> ProposedSize {
    offer(Some(width), Some(height))
}

fn size_of(view: &View, proposal: ProposedSize) -> Size {
    let tree = TreeRef::new();
    let mounted = mount(&tree, view);

    tree.size_that_fits(mounted.root(), proposal)
}

/// A view of a fixed ideal size that notes every offer it is given.
struct Recorder {
    ideal: Size,
    seen: Rc<RefCell<Vec<ProposedSize>>>,
}

struct RecorderElement {
    ideal: Size,
    seen: Rc<RefCell<Vec<ProposedSize>>>,
}

impl ElementKind for RecorderElement {
    fn name(&self) -> &'static str {
        "Recorder"
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, proposal: ProposedSize) -> Size {
        self.seen.borrow_mut().push(proposal);

        self.ideal
    }
}

impl ViewNode for Recorder {
    fn lower(&self, context: &LowerContext) -> ElementId {
        context.tree().insert(RecorderElement {
            ideal: self.ideal,
            seen: self.seen.clone(),
        })
    }
}

fn recorder(width: f32, height: f32) -> (View, Rc<RefCell<Vec<ProposedSize>>>) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let view = View::new(Recorder {
        ideal: Size::new(width, height),
        seen: seen.clone(),
    });

    (view, seen)
}

fn width_range(min: Option<f32>, ideal: Option<f32>, max: Option<f32>) -> FlexibleFrameOptions {
    let mut options = FlexibleFrameOptions::default();

    if let Some(min) = min {
        options = options.min_width(min);
    }
    if let Some(ideal) = ideal {
        options = options.ideal_width(ideal);
    }
    if let Some(max) = max {
        options = options.max_width(max);
    }

    options
}

#[test]
fn a_frame_with_only_a_maximum_fills_the_offer_up_to_it() {
    let filling = Rectangle.frame_flexible(width_range(None, None, Some(INFINITY)));

    // The content is offered 100 and takes it, and the frame is the content's.
    assert_eq!(size_of(&filling, both(100.0, 50.0)), Size::new(100.0, 50.0));

    // Nothing offered: the content's ideal 10, kept by the frame.
    assert_eq!(size_of(&filling, ProposedSize::unspecified()).width, 10.0);

    // An unbounded offer comes through.
    assert_eq!(size_of(&filling, ProposedSize::infinite()).width, INFINITY);

    // A maximum below the offer is the limit: the content is offered 40, and the frame is 40.
    let capped = Rectangle.frame_flexible(width_range(None, None, Some(40.0)));

    assert_eq!(size_of(&capped, both(100.0, 50.0)).width, 40.0);
}

#[test]
fn a_frame_with_a_minimum_is_at_least_that() {
    let at_least = Rectangle.frame_flexible(width_range(Some(100.0), None, None));

    // Offered 50, the content is offered 100, and the frame is 100.
    assert_eq!(size_of(&at_least, both(50.0, 50.0)).width, 100.0);

    // Offered more, it takes what the content takes of it.
    assert_eq!(size_of(&at_least, both(150.0, 50.0)).width, 150.0);
}

#[test]
fn a_frame_with_only_an_ideal_length_uses_it_where_nothing_is_offered() {
    let ideal = Rectangle.frame_flexible(width_range(None, Some(30.0), None));

    assert_eq!(size_of(&ideal, ProposedSize::unspecified()).width, 30.0);

    // Offered something it is the content's size, which took the offer.
    assert_eq!(size_of(&ideal, both(50.0, 50.0)).width, 50.0);
}

#[test]
fn a_flexible_frame_aligns_its_content() {
    let tree = TreeRef::new();
    let view = Rectangle.frame(20.0, 20.0).frame_flexible(
        FlexibleFrameOptions::default()
            .max_width(INFINITY)
            .max_height(INFINITY)
            .alignment(Alignment::BOTTOM_TRAILING),
    );
    let mounted = mount(&tree, &view);
    let root = mounted.root();

    tree.place(root, Point::default(), both(100.0, 80.0));

    let content = tree.children(tree.children(root)[0])[0];

    assert_eq!(tree.frame(root), Some(Rect::new(0.0, 0.0, 100.0, 80.0)));
    assert_eq!(tree.frame(content), Some(Rect::new(80.0, 60.0, 20.0, 20.0)));
}

#[test]
fn a_fixed_size_offers_nothing_on_the_axes_it_fixes() {
    let both_axes = Rectangle.fixed_size_axes(true, true);

    assert_eq!(
        size_of(&both_axes, both(100.0, 100.0)),
        Size::new(10.0, 10.0)
    );

    let width_only = Rectangle.fixed_size_axes(true, false);

    assert_eq!(
        size_of(&width_only, both(100.0, 90.0)),
        Size::new(10.0, 90.0)
    );

    let neither = Rectangle.fixed_size_axes(false, false);

    assert_eq!(size_of(&neither, both(100.0, 90.0)), Size::new(100.0, 90.0));

    // Placed in a larger frame it sits at the frame's alignment, at its ideal size.
    let tree = TreeRef::new();
    let framed = Rectangle.fixed_size_axes(true, true).frame(100.0, 100.0);
    let mounted = mount(&tree, &framed);

    tree.place(
        mounted.root(),
        Point::default(),
        ProposedSize::unspecified(),
    );

    let content = tree.children(tree.children(mounted.root())[0])[0];

    assert_eq!(tree.frame(content), Some(Rect::new(45.0, 45.0, 10.0, 10.0)));
}

#[test]
fn an_aspect_ratio_sizes_the_content_to_fit_or_to_cover() {
    let fit = Rectangle.aspect_ratio(2.0, ContentMode::Fit);
    let fill = Rectangle.aspect_ratio(2.0, ContentMode::Fill);

    // In 100 by 100: fit is 100 wide (the smaller of 100 and 100 * 2), and fill 200.
    assert_eq!(size_of(&fit, both(100.0, 100.0)), Size::new(100.0, 50.0));
    assert_eq!(size_of(&fill, both(100.0, 100.0)), Size::new(200.0, 100.0));

    // In a wide strip fit is limited by the height.
    assert_eq!(size_of(&fit, both(400.0, 50.0)), Size::new(100.0, 50.0));

    // With one side offered the other follows from the ratio.
    assert_eq!(
        size_of(&fit, offer(Some(100.0), None)),
        Size::new(100.0, 50.0)
    );
    assert_eq!(
        size_of(&fit, offer(None, Some(100.0))),
        Size::new(200.0, 100.0)
    );

    // An unbounded side is no side: the height decides.
    assert_eq!(
        size_of(&fit, offer(Some(INFINITY), Some(40.0))),
        Size::new(80.0, 40.0)
    );

    // With nothing to fit into the content's ideal width is kept: 10 wide and 5 high.
    assert_eq!(
        size_of(&fit, ProposedSize::unspecified()),
        Size::new(10.0, 5.0)
    );
    assert_eq!(
        size_of(&fit, ProposedSize::infinite()),
        Size::new(10.0, 5.0)
    );
}

#[test]
fn an_aspect_ratio_without_a_ratio_keeps_that_of_the_contents_ideal_size() {
    // A 40 by 20 content is 2 to 1, so in 100 by 100 it is offered 100 by 50.
    let (content, seen) = recorder(40.0, 20.0);
    let view = content.aspect_ratio_with(|o| o.mode(ContentMode::Fit));

    size_of(&view, both(100.0, 100.0));

    assert_eq!(seen.borrow().last(), Some(&both(100.0, 50.0)));

    // A square one is offered the smaller side.
    let square = Rectangle.aspect_ratio_with(|o| o.mode(ContentMode::Fit));

    assert_eq!(size_of(&square, both(100.0, 50.0)), Size::new(50.0, 50.0));

    // A content with no width has no shape to keep, and the offer goes on as it is.
    let (flat, seen) = recorder(0.0, 10.0);
    let kept = flat.aspect_ratio_with(|o| o.mode(ContentMode::Fit));

    size_of(&kept, both(100.0, 50.0));

    assert_eq!(seen.borrow().last(), Some(&both(100.0, 50.0)));
}

#[test]
fn an_aspect_ratio_places_the_content_at_its_origin_with_the_offer_at_the_ratio() {
    let tree = TreeRef::new();
    let view = Rectangle.aspect_ratio(2.0, ContentMode::Fit);
    let mounted = mount(&tree, &view);
    let root = mounted.root();

    tree.place(root, Point::new(5.0, 6.0), both(100.0, 100.0));

    let content = tree.children(root)[0];

    assert_eq!(tree.frame(root), Some(Rect::new(5.0, 6.0, 100.0, 50.0)));
    assert_eq!(tree.frame(content), Some(Rect::new(5.0, 6.0, 100.0, 50.0)));
}

#[test]
fn an_aspect_ratio_that_is_not_positive_and_finite_is_refused() {
    for ratio in [0.0, -1.0, f32::NAN, INFINITY] {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            Rectangle.aspect_ratio(ratio, ContentMode::Fit)
        }));

        let Err(payload) = outcome else {
            panic!("{ratio} was accepted");
        };
        let error = payload.downcast_ref::<Error>().expect("a usage error");

        assert_eq!(error.kind(), ErrorKind::Usage);
    }
}

#[test]
fn fixed_dimensions_and_ranges_compose() {
    // A frame of 50 by 50 inside a flexible one that is allowed to grow keeps the content's size.
    let view = Rectangle
        .frame_with(|o| o.width(50.0).height(50.0).alignment(Alignment::CENTER))
        .frame_flexible(
            FlexibleFrameOptions::default()
                .max_width(INFINITY)
                .max_height(INFINITY),
        );

    assert_eq!(size_of(&view, both(200.0, 100.0)), Size::new(200.0, 100.0));
    assert_eq!(
        size_of(&view.clone().into_view(), ProposedSize::unspecified()),
        Size::new(50.0, 50.0)
    );
}

#[test]
fn a_flexible_frame_offers_the_content_what_it_clamps_the_offer_to() {
    // Nothing offered: the ideal length.
    let (content, seen) = recorder(70.0, 70.0);
    let view = content.frame_flexible(width_range(None, Some(30.0), None));

    size_of(&view, ProposedSize::unspecified());

    assert_eq!(seen.borrow().last().map(|p| p.width), Some(Some(30.0)));

    // Offered less than the minimum, it is offered the minimum; more than the maximum, the maximum.
    let (content, seen) = recorder(70.0, 70.0);
    let view = content.frame_flexible(width_range(Some(100.0), None, None));

    size_of(&view, both(50.0, 50.0));

    assert_eq!(seen.borrow().last().map(|p| p.width), Some(Some(100.0)));

    let (content, seen) = recorder(70.0, 70.0);
    let view = content.frame_flexible(width_range(None, None, Some(40.0)));

    size_of(&view, both(90.0, 50.0));

    assert_eq!(seen.borrow().last().map(|p| p.width), Some(Some(40.0)));
}

#[test]
fn a_flexible_frame_with_only_an_ideal_length_is_the_size_of_content_that_ignores_the_offer() {
    // The content is 70 wide whatever it is offered: offered 50, the frame is 70, and offered
    // nothing it is the ideal length, 30, whatever the content is.
    let (content, _) = recorder(70.0, 70.0);
    let view = content.frame_flexible(width_range(None, Some(30.0), None));

    assert_eq!(size_of(&view, both(50.0, 50.0)).width, 70.0);
    assert_eq!(size_of(&view, ProposedSize::unspecified()).width, 30.0);
}

#[test]
fn a_maximum_limits_the_frame_even_when_the_content_is_larger() {
    let (content, _) = recorder(70.0, 70.0);
    let view = content.frame_flexible(width_range(None, None, Some(20.0)));

    assert_eq!(size_of(&view, both(50.0, 50.0)).width, 20.0);

    // Room for it: the content's size, as there is no minimum to go by.
    let (content, _) = recorder(10.0, 10.0);
    let view = content.frame_flexible(width_range(None, None, Some(200.0)));

    assert_eq!(size_of(&view, both(150.0, 50.0)).width, 150.0);

    // A minimum above the maximum is the minimum.
    let (content, _) = recorder(70.0, 70.0);
    let view = content.frame_flexible(width_range(Some(80.0), None, Some(20.0)));

    assert_eq!(size_of(&view, both(50.0, 50.0)).width, 80.0);
}

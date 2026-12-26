//! Rectangles, padding and frames, with the numbers the C++ tests of the same cases pin, and a
//! modifier of your own that panics.

use elg_core::AppCode;
use elg_geometry::{Alignment, Point, ProposedSize, Rect, Size};
use elg_ui::{
    ElementId, EnvironmentValues, IntoView, Layout, LayoutChild, LayoutModifier, Mount, Rectangle,
    TreeRef, View, ViewExt,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const INFINITY: f32 = f32::INFINITY;

fn mount(tree: &TreeRef, view: &View) -> Mount {
    Mount::new(tree, view, EnvironmentValues::new())
}

fn proposal(width: f32, height: f32) -> ProposedSize {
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

#[test]
fn a_rectangle_takes_what_it_is_offered_and_ten_by_ten_where_nothing_is() {
    let rectangle = Rectangle.into_view();

    assert_eq!(
        size_of(&rectangle, ProposedSize::unspecified()),
        Size::new(10.0, 10.0)
    );
    assert_eq!(
        size_of(&rectangle, ProposedSize::zero()),
        Size::new(0.0, 0.0)
    );
    assert_eq!(
        size_of(&rectangle, proposal(30.0, 40.0)),
        Size::new(30.0, 40.0)
    );

    // Not clamped to anything: that is how a stack asks for the most it can take.
    assert_eq!(
        size_of(&rectangle, ProposedSize::infinite()),
        Size::new(INFINITY, INFINITY)
    );

    let one_side = ProposedSize {
        width: Some(7.0),
        height: None,
    };

    assert_eq!(size_of(&rectangle, one_side), Size::new(7.0, 10.0));
}

#[test]
fn a_frame_gives_its_dimensions_whatever_it_is_offered_and_the_content_the_rest() {
    let fixed = Rectangle.frame(100.0, 100.0);

    assert_eq!(
        size_of(&fixed, proposal(10.0, 10.0)),
        Size::new(100.0, 100.0)
    );
    assert_eq!(
        size_of(&fixed, ProposedSize::infinite()),
        Size::new(100.0, 100.0)
    );
    assert_eq!(
        size_of(&fixed, ProposedSize::unspecified()),
        Size::new(100.0, 100.0)
    );

    // A dimension it does not set follows the content, which takes the offer there.
    let width_only = Rectangle.frame_with(|o| o.width(50.0).alignment(Alignment::CENTER));

    assert_eq!(
        size_of(&width_only, proposal(80.0, 70.0)),
        Size::new(50.0, 70.0)
    );
    assert_eq!(
        size_of(&width_only, ProposedSize::unspecified()),
        Size::new(50.0, 10.0)
    );
}

#[test]
fn a_frame_aligns_its_content() {
    for (alignment, expected) in [
        (Alignment::TOP_LEADING, Point::new(0.0, 0.0)),
        (Alignment::CENTER, Point::new(40.0, 30.0)),
        (Alignment::BOTTOM_TRAILING, Point::new(80.0, 60.0)),
    ] {
        let tree = TreeRef::new();
        let view = Rectangle
            .frame(20.0, 20.0)
            .frame_with(|o| o.width(100.0).height(80.0).alignment(alignment));
        let mounted = mount(&tree, &view);
        let root = mounted.root();

        tree.place(root, Point::default(), ProposedSize::unspecified());

        let inner_frame = tree.children(root)[0];
        let content = tree.children(inner_frame)[0];
        let frame = tree.frame(content).expect("placed");

        assert_eq!(
            (frame.x, frame.y),
            (expected.x, expected.y),
            "{alignment:?}"
        );
        assert_eq!((frame.width, frame.height), (20.0, 20.0));
    }
}

/// A modifier that panics while measuring when told to, and otherwise gives the content's size.
struct Breaking {
    fail: Rc<Cell<bool>>,
    /// How often it was asked for a size.
    calls: Rc<Cell<u32>>,
}

impl LayoutModifier for Breaking {
    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
    ) -> Size {
        self.calls.set(self.calls.get() + 1);

        assert!(!self.fail.get(), "the modifier is broken");

        content.size_that_fits(layout, proposal)
    }

    fn place(
        &self,
        layout: &mut Layout<'_>,
        bounds: Rect,
        proposal: ProposedSize,
        content: LayoutChild,
    ) {
        content.place(layout, Point::new(bounds.x, bounds.y), proposal);
    }
}

fn first_child(tree: &TreeRef, id: ElementId) -> ElementId {
    tree.children(id)[0]
}

#[test]
fn a_modifier_that_panics_has_no_size_and_is_reported_once_until_something_inside_changes() {
    let tree = TreeRef::new();
    let fail = Rc::new(Cell::new(true));
    let calls = Rc::new(Cell::new(0));

    let view = Rectangle.frame(30.0, 30.0).layout_modifier(Breaking {
        fail: fail.clone(),
        calls: calls.clone(),
    });

    elg_core::begin_app_errors();

    let mounted = mount(&tree, &view);
    let root = mounted.root();

    // No size, and what it holds is not placed.
    assert_eq!(
        tree.size_that_fits(root, proposal(100.0, 100.0)),
        Size::default()
    );

    tree.place(root, Point::default(), proposal(100.0, 100.0));

    let framed = first_child(&tree, root);

    assert_eq!(tree.frame(framed), None);

    // Asked again, it is not run again.
    assert_eq!(
        tree.size_that_fits(root, proposal(50.0, 50.0)),
        Size::default()
    );
    assert_eq!(calls.get(), 1);

    let heard = RefCell::new(Vec::new());

    elg_core::handle_app_errors(&mut |exception, code| {
        heard.borrow_mut().push((code, exception.message()));

        elg_core::ErrorAction::Resume
    });

    assert_eq!(
        *heard.borrow(),
        vec![(AppCode::Layout, "the modifier is broken".to_owned())]
    );

    // Something inside changes: it is tried again, and works now.
    fail.set(false);
    tree.invalidate_layout(first_child(&tree, root));

    assert_eq!(
        tree.size_that_fits(root, proposal(100.0, 100.0)),
        Size::new(30.0, 30.0)
    );
    assert_eq!(calls.get(), 2);

    elg_core::end_app_errors();
}

#[test]
fn a_frame_with_a_range_on_one_axis_and_a_length_on_the_other_is_a_flexible_frame() {
    let tree = TreeRef::new();
    let view = Rectangle.frame_with(|options| options.max_width(f32::INFINITY).height(30.0));
    let mounted = mount(&tree, &view);
    let root = mounted.root();

    tree.place_settled(
        root,
        Point::default(),
        ProposedSize {
            width: Some(120.0),
            height: Some(200.0),
        },
    );

    // It takes the width it is offered, and the height it was given.
    let frame = tree.frame(root).unwrap();

    assert_eq!((frame.width, frame.height), (120.0, 30.0));
}

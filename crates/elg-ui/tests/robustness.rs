//! What the audit of the view layer found: hangs, stale layout, cycles, leaks and panics in places
//! where app code runs.

use elg_core::{AppCode, Error, ErrorKind};
use elg_geometry::{Point, ProposedSize, Rect, Size};
use elg_reactive::{State, effect, flush_effects};
use elg_ui::{
    ElementId, ElementKind, EnvironmentValues, FlexibleFrameOptions, Group, HStack, IntoView,
    Layout, LayoutChild, LayoutModifier, LowerContext, Mount, Rectangle, Spacer, TreeRef, VStack,
    View, ViewExt, ViewNode,
};
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

fn mount(tree: &TreeRef, view: &View) -> Mount {
    Mount::new(tree, view, EnvironmentValues::new())
}

fn both(width: f32, height: f32) -> ProposedSize {
    ProposedSize {
        width: Some(width),
        height: Some(height),
    }
}

fn fixed(width: f32, height: f32) -> View {
    Rectangle.frame(width, height)
}

fn at_least(width: f32) -> View {
    Rectangle.frame_flexible(FlexibleFrameOptions::default().min_width(width))
}

fn usage_error(payload: &Box<dyn std::any::Any + Send>) -> &Error {
    let error = payload.downcast_ref::<Error>().expect("a usage error");

    assert_eq!(error.kind(), ErrorKind::Usage);

    error
}

#[test]
fn a_priority_that_is_not_a_number_counts_as_none_and_does_not_hang() {
    let view = HStack::new()
        .spacing(0.0)
        .child(at_least(20.0).layout_priority(f32::NAN))
        .child(at_least(20.0))
        .into_view();
    let tree = TreeRef::new();
    let mounted = mount(&tree, &view);

    tree.place(mounted.root(), Point::default(), both(100.0, 10.0));

    let widths: Vec<f32> = tree
        .children(mounted.root())
        .iter()
        .map(|child| tree.frame(*child).expect("placed").width)
        .collect();

    assert_eq!(widths, vec![50.0, 50.0]);
}

#[test]
fn a_group_is_laid_out_like_a_vertical_stack() {
    let view = Group::of(vec![fixed(10.0, 20.0), fixed(30.0, 5.0)]);
    let tree = TreeRef::new();
    let mounted = mount(&tree, &view);
    let root = mounted.root();

    assert_eq!(
        tree.size_that_fits(root, ProposedSize::unspecified()),
        Size::new(30.0, 33.0)
    );

    tree.place(root, Point::default(), ProposedSize::unspecified());

    let frames: Vec<Rect> = tree
        .children(root)
        .iter()
        .map(|child| tree.frame(*child).expect("placed"))
        .collect();

    assert_eq!(frames[1], Rect::new(0.0, 28.0, 30.0, 5.0));
}

#[test]
fn removing_or_adding_a_child_of_a_placed_tree_lays_it_out_again() {
    let tree = TreeRef::new();
    let view = VStack::new()
        .spacing(0.0)
        .children([fixed(10.0, 10.0), fixed(10.0, 10.0), fixed(10.0, 10.0)])
        .into_view();
    let mounted = mount(&tree, &view);
    let root = mounted.root();
    let at = Point::default();

    tree.place(root, at, ProposedSize::unspecified());

    assert_eq!(tree.frame(root).map(|frame| frame.height), Some(30.0));

    let children = tree.children(root);

    tree.remove(children[1]);
    tree.place(root, at, ProposedSize::unspecified());

    // The same place and proposal, and it is laid out again without the one that went.
    assert_eq!(tree.frame(root).map(|frame| frame.height), Some(20.0));
    assert_eq!(tree.frame(children[2]).map(|frame| frame.y), Some(10.0));

    // And again with one more.
    let more = Mount::new(&tree, &fixed(10.0, 10.0), EnvironmentValues::new());
    let added = more.root();

    tree.attach(root, added);
    tree.place(root, at, ProposedSize::unspecified());

    assert_eq!(tree.frame(root).map(|frame| frame.height), Some(30.0));
    assert_eq!(tree.frame(added).map(|frame| frame.y), Some(20.0));
}

#[test]
fn an_element_cannot_be_put_under_itself_or_under_what_is_below_it() {
    let tree = TreeRef::new();
    let view = Group::of(vec![fixed(1.0, 1.0)]);
    let mounted = mount(&tree, &view);
    let root = mounted.root();
    let child = tree.children(root)[0];

    for (parent, below) in [(root, root), (child, root)] {
        let outcome = catch_unwind(AssertUnwindSafe(|| tree.attach(parent, below)));
        let payload = outcome.expect_err("a cycle is refused");

        assert!(usage_error(&payload).message().contains("under itself"));
    }

    // Nothing was changed, and the tree can still be used and taken down.
    assert_eq!(tree.children(root), vec![child]);
    assert_eq!(tree.parent(root), None);

    drop(mounted);

    assert!(tree.is_empty());
}

/// An element that asks the tree for its children while it is measured.
struct Nosy {
    tree: TreeRef,
}

impl ElementKind for Nosy {
    fn name(&self) -> &'static str {
        "Nosy"
    }

    fn measure(&mut self, _: &mut Layout<'_>, element: ElementId, _: ProposedSize) -> Size {
        self.tree.children(element);

        Size::default()
    }
}

#[test]
fn every_call_on_the_tree_during_a_pass_is_refused_with_the_same_error() {
    let tree = TreeRef::new();
    let id = tree.insert(Nosy { tree: tree.clone() });

    let outcome = catch_unwind(AssertUnwindSafe(|| tree.size_that_fits(id, both(1.0, 1.0))));
    let payload = outcome.expect_err("asking the tree in a pass is refused");

    assert!(usage_error(&payload).message().contains("laid out"));
}

/// A view that panics when it is mounted, with a state that an effect of the mount reads.
struct Failing {
    state: State<i32>,
    reads: Rc<Cell<u32>>,
}

impl ViewNode for Failing {
    fn lower(&self, context: &LowerContext) -> ElementId {
        context.tree().insert(Nosy {
            tree: context.tree().clone(),
        });
        let (state, reads) = (self.state, self.reads.clone());

        effect(move || {
            state.get();
            reads.set(reads.get() + 1);
        });

        panic!("lowering fails");
    }
}

#[test]
fn a_mount_that_fails_ends_what_it_made_and_removes_its_elements() {
    let tree = TreeRef::new();
    let state = State::new(0);
    let reads = Rc::new(Cell::new(0));
    let view = Group::of(vec![
        fixed(1.0, 1.0),
        View::new(Failing {
            state,
            reads: reads.clone(),
        }),
    ]);

    let outcome = catch_unwind(AssertUnwindSafe(|| mount(&tree, &view)));

    assert!(outcome.is_err());

    // Nothing stays in the tree, and the effect it made is not running.
    assert!(tree.is_empty());

    state.set(1);
    flush_effects();

    assert_eq!(reads.get(), 1);
}

/// An element that panics while it places its children.
struct Clumsy {
    arranged: Rc<Cell<u32>>,
}

impl ElementKind for Clumsy {
    fn name(&self) -> &'static str {
        "Clumsy"
    }

    fn measure(&mut self, _: &mut Layout<'_>, _: ElementId, _: ProposedSize) -> Size {
        Size::new(5.0, 5.0)
    }

    fn arrange(&mut self, _: &mut Layout<'_>, _: ElementId, _: Rect, _: ProposedSize) {
        self.arranged.set(self.arranged.get() + 1);

        panic!("arranging fails");
    }
}

#[test]
fn an_arrangement_that_panicked_is_not_taken_for_one_that_finished() {
    let tree = TreeRef::new();
    let arranged = Rc::new(Cell::new(0));
    let id = tree.insert(Clumsy {
        arranged: arranged.clone(),
    });

    for _ in 0..2 {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            tree.place(id, Point::default(), both(10.0, 10.0));
        }));

        assert!(outcome.is_err());
    }

    // The second place was not skipped as already done.
    assert_eq!(arranged.get(), 2);
    assert!(tree.needs_arrange(id));
}

/// A modifier whose own priority panics.
struct Moody;

impl LayoutModifier for Moody {
    fn size_that_fits(
        &self,
        layout: &mut Layout<'_>,
        proposal: ProposedSize,
        content: LayoutChild,
    ) -> Size {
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

    fn layout_priority(&self) -> Option<f32> {
        panic!("priority fails");
    }
}

#[test]
fn a_priority_that_panics_is_reported_and_counts_as_none() {
    let view = HStack::new()
        .spacing(0.0)
        .child(at_least(20.0).layout_modifier(Moody))
        .child(at_least(20.0))
        .into_view();
    let tree = TreeRef::new();

    elg_core::begin_app_errors();

    let mounted = mount(&tree, &view);

    tree.place(mounted.root(), Point::default(), both(100.0, 10.0));

    let widths: Vec<f32> = tree
        .children(mounted.root())
        .iter()
        .map(|child| tree.frame(*child).expect("placed").width)
        .collect();

    let heard = RefCell::new(Vec::new());

    elg_core::handle_app_errors(&mut |_, code| {
        heard.borrow_mut().push(code);

        elg_core::ErrorAction::Resume
    });
    elg_core::end_app_errors();

    assert_eq!(widths, vec![50.0, 50.0]);
    assert!(heard.borrow().contains(&AppCode::Layout));
}

#[test]
fn an_unbounded_offer_gives_every_spacer_the_same() {
    let view = HStack::new()
        .child(Rectangle)
        .child(Spacer::new())
        .child(Spacer::new())
        .child(Rectangle)
        .into_view();
    let tree = TreeRef::new();
    let mounted = mount(&tree, &view);

    tree.place(mounted.root(), Point::default(), both(f32::INFINITY, 20.0));

    let widths: Vec<f32> = tree
        .children(mounted.root())
        .iter()
        .map(|child| tree.frame(*child).expect("placed").width)
        .collect();

    // Whatever is unbounded is so for all of it: the two rectangles alike, and the two spacers.
    assert_eq!(widths[0], widths[3]);
    assert_eq!(widths[1], widths[2]);
    assert!(widths.iter().all(|width| !width.is_nan()), "{widths:?}");
}

#[test]
fn a_modifier_of_your_own_written_as_a_function_applies_in_order() {
    // The frame holds the padded rectangle, and the last padding holds the frame.
    let view = Rectangle
        .apply(|content| content.padding(5))
        .apply(|content| content.frame(40.0, 30.0))
        .padding(10);
    let tree = TreeRef::new();
    let mounted = mount(&tree, &view);

    assert_eq!(
        tree.size_that_fits(mounted.root(), both(200.0, 200.0)),
        Size::new(60.0, 50.0)
    );

    // And a function that does not follow the order of writing shows that it is called at once.
    let order = RefCell::new(Vec::new());
    let _ = Rectangle
        .apply(|content| {
            order.borrow_mut().push(1);
            content
        })
        .apply(|content| {
            order.borrow_mut().push(2);
            content
        });

    assert_eq!(*order.borrow(), vec![1, 2]);
}

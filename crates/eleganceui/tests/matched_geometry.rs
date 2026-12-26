//! End-to-end `elg!` DSL tests for `Namespace`, `MatchedGeometryProperties`,
//! `MatchedGeometryOptions`, leading-dot shorthands, and `.matched_geometry` modifiers.

use eleganceui::dot::{DotTarget, TypedDotValues as _};
use eleganceui::prelude::*;
use std::marker::PhantomData;

fn target_is<T: ?Sized>(_: DotTarget<T>) {}

#[test]
fn matched_geometry_dot_helpers_and_shorthands_resolve_in_elg() {
    let view = Rectangle().into_view();

    target_is::<Prop<ItemKey>>(view.__elg_dot_matched_geometry_0());
    target_is::<Namespace>(view.__elg_dot_matched_geometry_1());
    target_is::<MatchedGeometryOptions>(view.__elg_options_matched_geometry());
    target_is::<MatchedGeometryProperties>(
        MatchedGeometryOptions::default().__elg_dot_properties_0(),
    );
    target_is::<UnitPoint>(MatchedGeometryOptions::default().__elg_dot_anchor_0());

    let props: MatchedGeometryProperties = (&MatchedGeometryOptions::default()
        .__elg_dot_properties_0())
        .__elg_values(PhantomData::<()>)
        .position;

    assert_eq!(props, MatchedGeometryProperties::Position);

    let ns = Namespace::new();
    let selected = State::new(0_usize);
    let built = elg! {
        ZStack(alignment: .top_leading) {
            RoundedRectangle(6)
                .fill(.accent)
                .matched_geometry("tab-{selected}", &ns, properties: .frame, anchor: .center, is_source: false)
            HStack(spacing: 4) {
                Rectangle()
                    .fill(.surface)
                    .frame(50, 24)
                    .matched_geometry("tab-0", &ns)
                Rectangle()
                    .fill(.surface)
                    .frame(80, 24)
                    .matched_geometry("tab-1", &ns, properties: .position, anchor: .top_leading)
                Rectangle()
                    .fill(.surface)
                    .frame(60, 24)
                    .matched_geometry("tab-2", &ns, properties: .size, is_source: true)
            }
        }
    }
    .into_view();

    set_frame_time(100.0);

    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &built, EnvironmentValues::new());
    let proposal = ProposedSize {
        width: Some(250.0),
        height: Some(60.0),
    };

    tree.place_settled(mounted.root(), Point::default(), proposal);
    end_update();

    with_animation(Animation::linear(1.0), || selected.set(1));
    flush_effects();

    let scope = LayoutAnimationScope::new(take_flush_animation());
    tree.place_settled(mounted.root(), Point::default(), proposal);
    drop(scope);
    end_update();

    set_frame_time(100.5);

    let list = tree.paint(mounted.root(), 1.0);

    assert!(list.animating);

    set_frame_time(0.0);
}

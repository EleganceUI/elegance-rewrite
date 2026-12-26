//! The typed helpers that `elg!` asks a receiver for, per method and parameter: what completion and the
//! lookup of a leading-dot name go by. A bare `.name` converts through `Into` where a method
//! has none, so these check the helper itself, which is what makes `.name` a field of the type
//! the parameter has.

use eleganceui::dot::{DotTarget, LocalDotValues as _, TypedDotValues as _};
use eleganceui::prelude::*;
use std::marker::PhantomData;

fn target_is<T: ?Sized>(_: DotTarget<T>) {}

#[test]
fn the_helpers_of_the_modifiers_say_the_type_of_each_parameter() {
    let view = Rectangle().into_view();

    target_is::<Edges>(view.__elg_dot_padding_edges_0());
    target_is::<Prop<f32>>(view.__elg_dot_padding_edges_1());
    target_is::<Prop<f32>>(view.__elg_dot_frame_0());
    target_is::<Prop<f32>>(view.__elg_dot_frame_1());
    target_is::<Prop<CornerRadii>>(view.__elg_dot_corner_radius_0());
    target_is::<Prop<CornerRadii>>(view.__elg_dot_corner_radii_0());
    target_is::<CoordinateSpace>(view.__elg_dot_on_geometry_change_0());
    target_is::<LayoutAxes>(view.__elg_dot_container_relative_frame_0());
    target_is::<Prop<ShapeStyle>>(view.__elg_dot_background_0());
    target_is::<Prop<Weight>>(view.__elg_dot_font_weight_0());
    target_is::<Prop<Font>>(view.__elg_dot_font_0());
    target_is::<Prop<ColorScheme>>(view.__elg_dot_color_scheme_0());
    target_is::<ContentMode>(view.__elg_dot_aspect_ratio_1());
    target_is::<Prop<TruncationMode>>(view.__elg_dot_truncation_mode_0());
    target_is::<Prop<TextAlignment>>(view.__elg_dot_multiline_text_alignment_0());
    target_is::<Prop<TruncationMode>>(Text("hi").__elg_dot_truncation_mode_0());
    target_is::<Prop<TextAlignment>>(Text("hi").__elg_dot_multiline_text_alignment_0());
    target_is::<Prop<TruncationMode>>(
        StyledText::new([TextRun::new("hi")]).__elg_dot_truncation_mode_0(),
    );
}

#[test]
fn typography_and_baseline_dot_shorthands_resolve_in_elg() {
    let view = elg! {
        HStack(alignment: .first_text_baseline) {
            Text("Price")
                .font(.title)
                .italic(true)
                .underline(true)
                .strikethrough(false)
                .monospaced_digits()
                .tracking(0.5)
                .line_spacing(4)
                .line_height(24)
                .line_limit(1)
                .truncation_mode(.middle)
                .multiline_text_alignment(.center)
            Text("Unit")
                .truncation_mode(.head)
        }
        .truncation_mode(.tail)
        .multiline_text_alignment(.trailing)
    };
    let last_baseline = elg! {
        HStack(alignment: .last_text_baseline) {
            Text("A")
        }
    };
    let _ = (view, last_baseline);
}

#[test]
fn the_helpers_of_builders_say_the_alignment_of_their_own_axis() {
    let list = || ForEach::new(State::new(vec![1_i32]), |n| *n, |n| Text(n.to_string()));
    let (rows, columns) = (list(), list());

    target_is::<HorizontalAlignment>(VStack::new().__elg_dot_alignment_0());
    target_is::<VerticalAlignment>(HStack::new().__elg_dot_alignment_0());
    target_is::<Alignment>(ZStack::new().__elg_dot_alignment_0());
    target_is::<HorizontalAlignment>(LazyVStack::new(rows).__elg_dot_alignment_0());
    target_is::<VerticalAlignment>(LazyHStack::new(columns).__elg_dot_alignment_0());
    target_is::<HorizontalAlignment>(
        <LazyVStack as eleganceui::__private::ElgNew<()>>::elg_new(()).__elg_dot_alignment_0(),
    );
    target_is::<VerticalAlignment>(
        <LazyHStack as eleganceui::__private::ElgNew<()>>::elg_new(()).__elg_dot_alignment_0(),
    );
    target_is::<Alignment>(FrameOptions::default().__elg_dot_alignment_0());
    target_is::<Prop<f32>>(FrameOptions::default().__elg_dot_max_width_0());
    target_is::<LayoutAxes>(ViewThatFits::new().__elg_dot_axes_0());
}

#[test]
fn one_method_name_has_the_type_of_its_receiver() {
    // `background` is a fill of a view and a colour of a run of text.
    target_is::<Prop<ShapeStyle>>(Rectangle().into_view().__elg_dot_background_0());
    target_is::<Color>(RunStyle::new().__elg_dot_background_0());
}

#[test]
fn what_cannot_be_named_has_no_namespace_and_not_that_of_a_trait() {
    let view = Rectangle().into_view();

    target_is::<elg_core::dot::NoDotValues>(view.__elg_dot_on_click_0());
}

#[test]
fn the_values_of_a_helper_are_those_of_its_type() {
    #[derive(Default, PartialEq, Debug)]
    struct FallbackMarker;

    let view = Rectangle().into_view();
    let edges: Edges = (&view.__elg_dot_padding_edges_0())
        .__elg_values(PhantomData::<FallbackMarker>)
        .horizontal;
    let style: Prop<ShapeStyle> = (&view.__elg_dot_background_0())
        .__elg_values(PhantomData::<FallbackMarker>)
        .accent
        .into_prop();
    let fallback: FallbackMarker =
        (&view.__elg_dot_on_click_0()).__elg_values(PhantomData::<FallbackMarker>);

    assert_eq!(edges, Edges::HORIZONTAL);
    assert_eq!(fallback, FallbackMarker);
    let _ = style;
}

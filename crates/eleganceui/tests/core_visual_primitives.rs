//! Facade and `elg!` DSL integration tests for core visual primitives.

use eleganceui::prelude::*;

#[test]
fn dsl_supports_gradient_text_per_edge_hairline_borders_continuous_corners_and_svg() {
    let gradient = LinearGradient::colors([Color::rgb(1.0, 0.2, 0.4), Color::rgb(0.2, 0.4, 1.0)])
        .from_to(UnitPoint::LEADING, UnitPoint::TRAILING);
    let svg_markup = r#"<svg viewBox="0 0 24 24"><path d="M4 12 L10 18 L20 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#;

    let view = elg! {
        VStack(spacing: 12) {
            Text("Gradient Title")
                .font(.title)
                .foreground_style(gradient.clone())

            HStack(spacing: 8) {
                Svg(svg_markup)
                    .resizable()
                    .content_mode(.fit)
                    .frame(24, 24)
                    .foreground_style(.accent)

                Text("Item")
            }
            .padding(8)
            .border_edges(.bottom, .outline, .hairline)

            RoundedRectangle(16, .continuous)
                .fill(.surface)
                .stroke_border(.outline, .hairline)
                .frame(120, 60)

            RoundedRectangle(12)
                .corner_style(.continuous)
                .fill(.accent)
                .frame(80, 40)

            Rectangle()
                .fill(.surface)
                .frame(100, 40)
                .continuous_corner_radius(10)
                .border(.outline, .hairline)
        }
    }
    .into_view();

    let tree = TreeRef::new();
    let mounted = Mount::new(&tree, &view, EnvironmentValues::new());
    let proposal = ProposedSize::from(Size::new(300.0, 300.0));
    let size = tree.size_that_fits(mounted.root(), proposal);
    assert!(size.width > 0.0 && size.height > 0.0);

    tree.place(mounted.root(), Point::default(), proposal);
    let painted = tree.paint(mounted.root(), 2.0);
    assert!(!painted.commands.is_empty());
}

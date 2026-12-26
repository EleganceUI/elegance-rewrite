//! Facade re-export and `elg!` DSL coverage for Issue #69 visual effects, gradients, text
//! shadows/outlines, and opt-in transformed hit testing.

use eleganceui::prelude::*;

#[test]
fn facade_and_dsl_expose_new_visual_effect_and_gradient_apis() {
    let shadow = State::new(Shadow::default());
    let text_shadow = State::new(TextShadow::new(Color::BLACK.with_alpha(0.5), 4.0, 0.0, 2.0));
    let gradient = LinearGradient::angle(
        45.0,
        Stops::evenly(&[Color::rgb(0.0, 0.0, 1.0), Color::rgb(1.0, 1.0, 0.0)]),
    )
    .spread(SpreadMode::Reflect)
    .color_space(ColorSpace::Oklch);

    let _view: View = elg! {
        VStack(spacing: 12) {
            Rectangle()
                .fill(gradient)
                .frame(120, 60)
                .shadow(shadow)
                .inner_shadow(Shadow::NONE)
                .rotation_effect(30.0)
                .hit_test_transformed(true)

            Text("Outlined Caption")
                .text_shadow(text_shadow)
                .text_stroke(.black, 1.5)

            Text("Builder Caption")
                .text_shadow_with(|s| s.color(.black).radius(3).y(1))
                .text_outline(.white, 1.0)
        }
    }
    .into_view();

    // Dot syntax converts cleanly for SpreadMode and ColorSpace.
    let _: SpreadMode = eleganceui::dot::pad::NEW.into();
    let _: SpreadMode = eleganceui::dot::repeat::NEW.into();
    let _: SpreadMode = eleganceui::dot::reflect::NEW.into();
    let _: ColorSpace = eleganceui::dot::srgb::NEW.into();
    let _: ColorSpace = eleganceui::dot::oklab::NEW.into();
    let _: ColorSpace = eleganceui::dot::oklch::NEW.into();

    let _ = Color::rgb(0.0, 0.0, 1.0).mix_in(Color::rgb(1.0, 1.0, 0.0), 0.5, ColorSpace::Oklab);
    let _ = TextStroke::new(Color::BLACK, 1.0);
}

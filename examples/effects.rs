//! Gradients, shadows, blur, a path and a rotation: what the renderer has beyond rectangles and text,
//! to see on a desktop (`cargo run -p eleganceui-examples --example effects`) and in a page
//! (`cargo xtask web effects --serve`, with `?effects=full` in the address for all of them).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eleganceui::prelude::*;
use elg_geometry::{FillRule, Path, Point};
use elg_paint::{Color, GradientStop, LinearGradient, RadialGradient, Shadow, ShapeStyle, Stops};

fn color(r: f32, g: f32, b: f32) -> Color {
    Color::new(r, g, b, 1.0)
}

fn stops(from: Color, to: Color) -> Stops {
    Stops(vec![
        GradientStop::new(from, 0.0),
        GradientStop::new(to, 1.0),
    ])
}

fn linear() -> View {
    let gradient = LinearGradient::new(
        stops(color(1.0, 0.2, 0.2), color(0.2, 0.2, 1.0)),
        UnitPoint::LEADING,
        UnitPoint::TRAILING,
    );

    Rectangle()
        .fill(ShapeStyle::Linear(gradient))
        .frame(80.0, 50.0)
}

fn radial() -> View {
    let gradient = RadialGradient::new(
        stops(color(1.0, 0.9, 0.2), color(0.1, 0.4, 0.2)),
        UnitPoint::CENTER,
        0.0,
        40.0,
    );

    Rectangle()
        .fill(ShapeStyle::Radial(gradient))
        .frame(80.0, 50.0)
}

fn shadowed() -> View {
    let shadow = Shadow {
        color: Color::new(0.0, 0.0, 0.0, 0.6),
        radius: 12.0,
        x: 4.0,
        y: 6.0,
        spread: 0.0,
    };

    Rectangle()
        .fill(color(0.95, 0.95, 0.95))
        .frame(80.0, 50.0)
        .shadow(shadow)
}

fn blurred() -> View {
    Rectangle()
        .fill(color(0.1, 0.6, 0.3))
        .frame(80.0, 50.0)
        .blur(6.0)
}

fn triangle() -> View {
    Shape::custom(
        |r| {
            let mut path = Path::new();

            path.move_to(Point::new(r.x + r.width / 2.0, r.y))
                .line_to(Point::new(r.max_x(), r.max_y()))
                .line_to(Point::new(r.x, r.max_y()))
                .close();

            path
        },
        FillRule::NonZero,
    )
    .fill(color(0.8, 0.3, 0.7))
    .frame(80.0, 50.0)
}

fn turned() -> View {
    Rectangle()
        .fill(color(0.2, 0.5, 0.9))
        .frame(60.0, 36.0)
        .rotation_effect(25.0)
        .opacity(0.7)
        .frame(80.0, 50.0)
}

#[component]
fn Gallery() -> impl IntoView {
    gallery()
}

fn gallery() -> View {
    let row = |first: View, second: View, third: View| {
        HStack::new()
            .spacing(24.0)
            .children([first, second, third])
            .into_view()
    };

    VStack::new()
        .spacing(24.0)
        .children([
            row(linear(), radial(), shadowed()),
            row(blurred(), triangle(), turned()),
        ])
        .padding(32.0)
        .into_view()
}

fn main() -> Result<std::process::ExitCode, Error> {
    let app = App::new();

    app.window(WindowDesc::new("Effects").size(420, 260), Gallery);
    app.run()
}

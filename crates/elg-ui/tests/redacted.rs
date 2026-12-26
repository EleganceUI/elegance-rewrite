//! `.redacted`, `.unredacted`, and `.redaction_style`: environment-propagated skeleton
//! placeholders for text and standard controls.

mod common;

use common::Window;
use elg_geometry::Size;
use elg_paint::{Color, ShapeStyle};
use elg_reactive::{State, flush_effects};
use elg_render::display::Command;
use elg_ui::{
    AccessRole, Button, Checkbox, ColorScheme, EnvironmentExt, Progress, RangeSlider, RedactedExt,
    Slider, StyledText, Text, TextField, TextRun, Toggle, VStack, ViewExt,
    build_accessibility_tree,
};
use std::cell::Cell;
use std::rc::Rc;

fn count_glyphs_and_rects(window: &Window) -> (usize, usize) {
    let list = window.tree.paint(window.root, 1.0);
    let glyphs = list
        .commands
        .iter()
        .filter(|cmd| matches!(cmd, Command::Glyphs(_)))
        .count();
    let rects = list
        .commands
        .iter()
        .filter(|cmd| matches!(cmd, Command::Rect(_)))
        .count();

    (glyphs, rects)
}

#[test]
fn redacted_text_preserves_layout_renders_rounded_bars_and_hides_from_accessibility() {
    let loading = State::new(false);
    let window = Window::sized(
        Text::new("Hello skeleton world\nSecond line").redacted(loading),
        200.0,
        100.0,
    );

    let normal_frame = window.tree.frame(window.root).unwrap();
    let (glyphs_normal, _) = count_glyphs_and_rects(&window);
    assert!(glyphs_normal > 0, "unredacted text draws glyphs");

    // Toggle redaction on reactively.
    loading.set(true);
    flush_effects();
    window.relayout();

    let redacted_frame = window.tree.frame(window.root).unwrap();
    assert_eq!(
        normal_frame, redacted_frame,
        "redaction must preserve exact measured layout"
    );

    let list = window.tree.paint(window.root, 1.0);
    let glyphs: usize = list
        .commands
        .iter()
        .filter(|cmd| matches!(cmd, Command::Glyphs(_)))
        .count();
    let rects: Vec<_> = list
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            Command::Rect(rect) => Some(rect),
            _ => None,
        })
        .collect();

    assert_eq!(glyphs, 0, "redacted text draws no glyphs");
    assert_eq!(
        rects.len(),
        2,
        "two lines produce two rounded skeleton bars"
    );
    assert!(
        rects.iter().all(|rect| rect.radii.top_left > 0.0),
        "skeleton bars have rounded corners"
    );

    // Redacted text is hidden from screen readers.
    let access = build_accessibility_tree(
        &window.tree,
        window.root,
        "Test",
        Size::new(200.0, 100.0),
        None,
    );
    let labels: Vec<_> = access
        .nodes
        .iter()
        .filter(|node| node.info.role == AccessRole::Label)
        .collect();
    assert!(
        labels.is_empty(),
        "redacted text hides content from accessibility"
    );

    // Toggling off restores normal glyphs without remounting.
    loading.set(false);
    flush_effects();
    let (glyphs_restored, _) = count_glyphs_and_rects(&window);
    assert!(glyphs_restored > 0);
}

#[test]
fn unredacted_opts_descendant_out_and_redaction_style_customizes_fill() {
    let custom = Color::rgb(0.8, 0.2, 0.4);
    let window = Window::sized(
        VStack::new()
            .child(Text::new("Hidden"))
            .child(Text::new("Visible").unredacted())
            .redacted(true)
            .redaction_style(custom),
        200.0,
        100.0,
    );

    let list = window.tree.paint(window.root, 1.0);
    let glyphs = list
        .commands
        .iter()
        .filter(|cmd| matches!(cmd, Command::Glyphs(_)))
        .count();
    let custom_rects = list
        .commands
        .iter()
        .filter(|cmd| matches!(cmd, Command::Rect(rect) if rect.fill == ShapeStyle::Color(custom)))
        .count();

    assert!(glyphs > 0, "unredacted child renders its glyphs");
    assert_eq!(
        custom_rects, 1,
        "redacted sibling uses the custom redaction_style fill"
    );
}

#[test]
fn default_redaction_fill_adapts_to_color_scheme() {
    let light = Window::sized(
        Text::new("Sample")
            .redacted(true)
            .color_scheme(ColorScheme::Light),
        200.0,
        50.0,
    );
    let dark = Window::sized(
        Text::new("Sample")
            .redacted(true)
            .color_scheme(ColorScheme::Dark),
        200.0,
        50.0,
    );

    let first_fill = |w: &Window| {
        w.tree
            .paint(w.root, 1.0)
            .commands
            .into_iter()
            .find_map(|cmd| match cmd {
                Command::Rect(rect) => Some(rect.fill),
                _ => None,
            })
    };

    let light_fill = first_fill(&light).expect("light placeholder rect");
    let dark_fill = first_fill(&dark).expect("dark placeholder rect");
    assert_ne!(light_fill, dark_fill, "placeholder colour adapts to scheme");
}

#[test]
fn redacted_standard_controls_render_placeholders_and_ignore_interaction() {
    let clicks = Rc::new(Cell::new(0_usize));
    let clicks_in = clicks.clone();
    let toggled = State::new(false);
    let checked = State::new(false);
    let slider_val = State::new(0.5_f32);
    let range_val = State::new(0.2_f32..=0.8_f32);
    let field_text = State::new("secret".to_owned());

    let mut window = Window::sized(
        VStack::new()
            .spacing(8.0)
            .child(
                Button::new("Save", move || clicks_in.set(clicks_in.get() + 1)).frame(100.0, 32.0),
            )
            .child(Toggle::new("Notify", toggled))
            .child(Checkbox::new("Agree", checked))
            .child(TextField::new("Name", field_text))
            .child(Slider::new(slider_val))
            .child(RangeSlider::new(range_val))
            .child(Progress::new(0.6))
            .child(StyledText::new([TextRun::new("Styled")]))
            .redacted(true),
        240.0,
        320.0,
    );

    let list = window.tree.paint(window.root, 1.0);
    let glyphs = list
        .commands
        .iter()
        .filter(|cmd| matches!(cmd, Command::Glyphs(_)))
        .count();
    let rects = list
        .commands
        .iter()
        .filter(|cmd| matches!(cmd, Command::Rect(_)))
        .count();

    assert_eq!(glyphs, 0, "redacted controls draw no text glyphs");
    assert!(
        rects >= 8,
        "each redacted control draws a rounded placeholder rectangle"
    );
    assert!(
        !list.animating,
        "redacted progress indicator does not request animation frames"
    );

    // Clicking the redacted button does nothing.
    window.click(50.0, 16.0);
    assert_eq!(clicks.get(), 0);
    assert!(!toggled.get());
    assert!(!checked.get());
}

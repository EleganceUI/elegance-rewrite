//! A frame of a window: its root laid out and painted.

use crate::layout::aligned_position;
use crate::tree::{ElementId, TreeRef};
use elg_geometry::{Alignment, ProposedSize, Rect, Size};
use elg_paint::Color;
use elg_render::display::Scene;

/// What a frame made, and whether the window needs another one because something animates.
pub struct Frame {
    pub scene: Scene,
    pub animating: bool,
    /// When the window needs a frame, though nothing animates: a caret blinks.
    pub wake_at: Option<f64>,
}

/// Lays out `root` in a window of `size` points, centred at the size it measured, and paints it at
/// `scale` pixels to a point, on `background`.
pub fn build_frame(
    tree: &TreeRef,
    root: ElementId,
    size: Size,
    scale: f32,
    background: Color,
) -> Frame {
    let _tick_layout = if tree.tick_frame() {
        elg_reactive::flush_effects();

        elg_animation::take_flush_animation()
            .map(|animation| elg_animation::LayoutAnimationScope::new(Some(animation)))
    } else {
        None
    };

    let proposal = ProposedSize {
        width: Some(size.width),
        height: Some(size.height),
    };
    let window = Rect::new(0.0, 0.0, size.width, size.height);

    {
        elg_core::elg_zone!("layout");

        let fitted = {
            elg_core::elg_zone!("measure");

            tree.size_that_fits(root, proposal)
        };

        elg_core::elg_zone!("place");

        // Laid out again while elements that make their children as they are laid out ask to.
        tree.place_settled(
            root,
            aligned_position(window, fitted, Alignment::CENTER),
            proposal,
        );
    }

    let list = {
        elg_core::elg_zone!("paint");

        tree.paint(root, scale)
    };

    Frame {
        scene: Scene {
            size,
            scale,
            background,
            commands: list.commands,
        },
        animating: list.animating,
        wake_at: list.wake_at,
    }
}

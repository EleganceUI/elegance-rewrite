//! Transitions: how a view looks while it is being inserted or removed.

use elg_geometry::{Alignment, Edges, HorizontalAlignment, Size, VerticalAlignment};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Effect {
    opacity: f32,
    scale: f32,
    x: f32,
    y: f32,
    /// Offset in whole view widths and heights; negative is toward the leading/top side.
    edge_x: f32,
    edge_y: f32,
    anchor_x: f32,
    anchor_y: f32,
}

impl Default for Effect {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            scale: 1.0,
            x: 0.0,
            y: 0.0,
            edge_x: 0.0,
            edge_y: 0.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
        }
    }
}

impl Effect {
    fn merged(a: Effect, b: Effect) -> Effect {
        let b_anchored = b.anchor_x != 0.5 || b.anchor_y != 0.5;
        let anchor = if b_anchored { b } else { a };
        Effect {
            opacity: a.opacity * b.opacity,
            scale: a.scale * b.scale,
            x: a.x + b.x,
            y: a.y + b.y,
            edge_x: a.edge_x + b.edge_x,
            edge_y: a.edge_y + b.edge_y,
            anchor_x: anchor.anchor_x,
            anchor_y: anchor.anchor_y,
        }
    }
}

/// How a view looks at one moment of a transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Opacity, 0 to 1.
    pub opacity: f32,
    /// Scale factor around the anchor.
    pub scale: f32,
    /// Horizontal offset in points.
    pub x: f32,
    /// Vertical offset in points.
    pub y: f32,
    /// Where scaling is anchored, 0 (leading) to 1 (trailing).
    pub anchor_x: f32,
    /// Where scaling is anchored, 0 (top) to 1 (bottom).
    pub anchor_y: f32,
}

impl Default for Pose {
    /// The view in place: opaque, not scaled or moved.
    fn default() -> Self {
        Self {
            opacity: 1.0,
            scale: 1.0,
            x: 0.0,
            y: 0.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
        }
    }
}

/// The look of a view as it appears and as it disappears.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Transition {
    insertion: Effect,
    removal: Effect,
}

impl Transition {
    /// No change: the view appears and disappears in place.
    pub fn identity() -> Self {
        Self::default()
    }

    /// Fades in and out.
    pub fn opacity() -> Self {
        let effect = Effect {
            opacity: 0.0,
            ..Effect::default()
        };
        Self {
            insertion: effect,
            removal: effect,
        }
    }

    /// Grows from and shrinks to `from` times its size, around `anchor`.
    pub fn scale(from: f32, anchor: Alignment) -> Self {
        let anchor_x = match anchor.horizontal {
            HorizontalAlignment::Leading => 0.0,
            HorizontalAlignment::Center => 0.5,
            HorizontalAlignment::Trailing => 1.0,
        };
        let anchor_y = match anchor.vertical {
            VerticalAlignment::Top => 0.0,
            VerticalAlignment::Center => 0.5,
            VerticalAlignment::Bottom
            | VerticalAlignment::FirstTextBaseline
            | VerticalAlignment::LastTextBaseline => 1.0,
        };
        let effect = Effect {
            scale: from,
            anchor_x,
            anchor_y,
            ..Effect::default()
        };
        Self {
            insertion: effect,
            removal: effect,
        }
    }

    /// Moves in from and out to a fixed offset, in points.
    pub fn offset(x: f32, y: f32) -> Self {
        let effect = Effect {
            x,
            y,
            ..Effect::default()
        };
        Self {
            insertion: effect,
            removal: effect,
        }
    }

    /// Slides in from and out to the given edges. Opposite edges cancel.
    pub fn slide_to(edges: Edges) -> Self {
        let mut effect = Effect::default();
        if edges.contains(Edges::LEADING) {
            effect.edge_x -= 1.0;
        }
        if edges.contains(Edges::TRAILING) {
            effect.edge_x += 1.0;
        }
        if edges.contains(Edges::TOP) {
            effect.edge_y -= 1.0;
        }
        if edges.contains(Edges::BOTTOM) {
            effect.edge_y += 1.0;
        }
        Self {
            insertion: effect,
            removal: effect,
        }
    }

    /// Slides in from the leading edge and out through the trailing one.
    pub fn slide() -> Self {
        Self::asymmetric(
            Self::slide_to(Edges::LEADING),
            Self::slide_to(Edges::TRAILING),
        )
    }

    /// Uses the insertion of `insertion` and the removal of `removal`.
    pub fn asymmetric(insertion: Transition, removal: Transition) -> Self {
        Self {
            insertion: insertion.insertion,
            removal: removal.removal,
        }
    }

    /// Applies both transitions at once: opacities and scales multiply, offsets add.
    pub fn combined(self, other: Transition) -> Self {
        Self {
            insertion: Effect::merged(self.insertion, other.insertion),
            removal: Effect::merged(self.removal, other.removal),
        }
    }

    /// Returns a reduced-motion equivalent of this transition: spatial motion (scaling, offsets,
    /// or edge slides) falls back to a subtle opacity cross-fade, while [`Transition::identity`]
    /// and pure opacity transitions stay unchanged.
    pub fn reduced(&self) -> Self {
        let has_motion = |effect: Effect| {
            (effect.scale - 1.0).abs() > f32::EPSILON
                || effect.x != 0.0
                || effect.y != 0.0
                || effect.edge_x != 0.0
                || effect.edge_y != 0.0
        };
        let adapt = |effect: Effect| {
            if has_motion(effect) {
                Effect {
                    opacity: 0.0,
                    ..Effect::default()
                }
            } else {
                effect
            }
        };

        Self {
            insertion: adapt(self.insertion),
            removal: adapt(self.removal),
        }
    }

    /// The look at `progress`, 0 being fully transitioned and 1 fully in place, for a view of
    /// `size` that is being removed or inserted.
    pub fn pose(&self, progress: f32, removal: bool, size: Size) -> Pose {
        let effect = if removal {
            self.removal
        } else {
            self.insertion
        };
        let away = 1.0 - progress;
        Pose {
            opacity: effect.opacity + (1.0 - effect.opacity) * progress,
            scale: effect.scale + (1.0 - effect.scale) * progress,
            x: away * (effect.x + effect.edge_x * size.width),
            y: away * (effect.y + effect.edge_y * size.height),
            anchor_x: effect.anchor_x,
            anchor_y: effect.anchor_y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size::new(100.0, 40.0);

    #[test]
    fn the_identity_transition_stays_in_place() {
        for progress in [0.0, 0.5, 1.0] {
            let pose = Transition::identity().pose(progress, false, SIZE);
            assert_eq!(
                (pose.opacity, pose.scale, pose.x, pose.y),
                (1.0, 1.0, 0.0, 0.0)
            );
        }
    }

    #[test]
    fn opacity_and_scale_run_from_their_start_to_in_place() {
        let fade = Transition::opacity();
        assert_eq!(fade.pose(0.0, false, SIZE).opacity, 0.0);
        assert_eq!(fade.pose(1.0, false, SIZE).opacity, 1.0);
        let scale = Transition::scale(0.0, Alignment::TOP_LEADING);
        let pose = scale.pose(0.5, true, SIZE);
        assert_eq!((pose.scale, pose.anchor_x, pose.anchor_y), (0.5, 0.0, 0.0));
    }

    #[test]
    fn slides_move_by_whole_view_sizes_and_opposite_edges_cancel() {
        let pose = Transition::slide().pose(0.0, false, SIZE);
        assert_eq!((pose.x, pose.y), (-100.0, 0.0));
        let pose = Transition::slide().pose(0.0, true, SIZE);
        assert_eq!(pose.x, 100.0);
        assert_eq!(
            Transition::slide_to(Edges::HORIZONTAL)
                .pose(0.0, false, SIZE)
                .x,
            0.0
        );
        assert_eq!(
            Transition::slide_to(Edges::BOTTOM).pose(0.5, false, SIZE).y,
            20.0
        );
    }

    #[test]
    fn combining_multiplies_opacity_and_adds_offsets() {
        let both = Transition::opacity()
            .combined(Transition::offset(10.0, 4.0))
            .combined(Transition::opacity());
        let pose = both.pose(0.0, false, SIZE);
        assert_eq!((pose.opacity, pose.x, pose.y), (0.0, 10.0, 4.0));
        let anchored =
            Transition::scale(0.5, Alignment::BOTTOM_TRAILING).combined(Transition::opacity());
        assert_eq!(anchored.pose(0.0, false, SIZE).anchor_x, 1.0);
    }

    #[test]
    fn reduced_transition_replaces_spatial_motion_with_opacity_and_keeps_identity() {
        assert_eq!(Transition::identity().reduced(), Transition::identity());
        assert_eq!(Transition::opacity().reduced(), Transition::opacity());
        assert_eq!(Transition::slide().reduced(), Transition::opacity());
        assert_eq!(
            Transition::scale(0.5, Alignment::CENTER).reduced(),
            Transition::opacity()
        );
        assert_eq!(
            Transition::offset(20.0, 0.0).reduced(),
            Transition::opacity()
        );
    }
}

//! System accessibility, internationalization, and safe-area environment keys.

use crate::environment::{EnvironmentKey, EnvironmentValues};
use elg_geometry::{LayoutDirection, SafeAreaInsets};

/// Minimum dynamic text scale multiplier accepted by view typography.
const MIN_TEXT_SCALE: f32 = 0.5;
/// Maximum dynamic text scale multiplier accepted by view typography.
const MAX_TEXT_SCALE: f32 = 4.0;

/// Sanitizes a dynamic text scale multiplier into a safe finite range (`0.5..=4.0`), falling back
/// to `1.0` for non-finite or non-positive values.
pub(crate) fn sanitize_text_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(MIN_TEXT_SCALE, MAX_TEXT_SCALE)
    } else {
        1.0
    }
}

/// Whether reduced motion is active for views in this environment (defaults to `false`).
///
/// When `true`, layout animations snap immediately and spatial transitions fall back to subtle
/// opacity fades unless an animation explicitly opts out via `Animation::ignores_reduced_motion`.
pub struct ReducedMotionKey;

impl EnvironmentKey for ReducedMotionKey {
    type Value = bool;

    const NAME: &'static str = "elg.reduced_motion";

    fn default_value(_: &EnvironmentValues) -> bool {
        false
    }
}

/// Dynamic accessibility text scale multiplier applied to `Text`, `StyledText`, and `TextField`
/// font sizes (defaults to `1.0`).
pub struct DynamicTypeScaleKey;

impl EnvironmentKey for DynamicTypeScaleKey {
    type Value = f32;

    const NAME: &'static str = "elg.dynamic_type_scale";

    fn default_value(_: &EnvironmentValues) -> f32 {
        1.0
    }
}

/// Alias for [`DynamicTypeScaleKey`].
pub type TextScaleKey = DynamicTypeScaleKey;

/// Horizontal layout and reading direction for views in this environment (defaults to
/// [`LayoutDirection::LeftToRight`]).
pub struct LayoutDirectionKey;

impl EnvironmentKey for LayoutDirectionKey {
    type Value = LayoutDirection;

    const NAME: &'static str = "elg.layout_direction";

    fn default_value(_: &EnvironmentValues) -> LayoutDirection {
        LayoutDirection::LeftToRight
    }
}

/// Physical safe-area insets of the enclosing window in logical points (defaults to
/// [`SafeAreaInsets::ZERO`]).
pub struct SafeAreaInsetsKey;

impl EnvironmentKey for SafeAreaInsetsKey {
    type Value = SafeAreaInsets;

    const NAME: &'static str = "elg.safe_area_insets";

    fn default_value(_: &EnvironmentValues) -> SafeAreaInsets {
        SafeAreaInsets::ZERO
    }
}

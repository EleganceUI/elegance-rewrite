//! Shared parsing and clamping helpers for operating-system and browser accessibility
//! preferences (reduced motion, dynamic text scale, and CSS safe-area inset lengths).

/// Minimum accessibility text scale factor reported from system settings.
pub const MIN_SYSTEM_TEXT_SCALE: f32 = 1.0;

/// Maximum accessibility text scale factor reported from system settings.
pub const MAX_SYSTEM_TEXT_SCALE: f32 = 2.25;

/// Clamps an OS-reported accessibility text scale factor into a safe finite range
/// (`1.0..=2.25`), returning `1.0` for non-finite or non-positive values.
pub fn clamp_system_text_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(MIN_SYSTEM_TEXT_SCALE, MAX_SYSTEM_TEXT_SCALE)
    } else {
        1.0
    }
}

/// Converts Windows' `HKCU\Software\Microsoft\Accessibility\TextScaleFactor` DWORD percentage
/// (typically `100` to `225`) into a clamped scale factor (`1.0..=2.25`).
#[cfg_attr(not(all(feature = "system", windows)), allow(dead_code))]
pub fn text_scale_from_registry_percent(percent: u32) -> f32 {
    if percent == 0 {
        return 1.0;
    }

    clamp_system_text_scale(percent as f32 / 100.0)
}

/// Converts Windows' `SPI_GETCLIENTAREAANIMATION` boolean (`true` = animations enabled) into a
/// reduced-motion flag (`true` = reduce motion).
#[cfg_attr(not(all(feature = "system", windows)), allow(dead_code))]
pub const fn reduced_motion_from_client_area_animation(animations_enabled: bool) -> bool {
    !animations_enabled
}

/// Parses a GTK `settings.ini` file for `gtk-enable-animations`, returning `Some(true)` when
/// animations are enabled and `Some(false)` when disabled.
#[cfg_attr(not(all(feature = "system", target_os = "linux")), allow(dead_code))]
pub fn parse_gtk_enable_animations(contents: &str) -> Option<bool> {
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            continue;
        };

        if key.trim() != "gtk-enable-animations" {
            continue;
        }

        let value = value.trim();
        if value == "0" || value.eq_ignore_ascii_case("false") || value.eq_ignore_ascii_case("no") {
            return Some(false);
        }
        if value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes") {
            return Some(true);
        }
    }

    None
}

/// Parses a CSS pixel value such as `"16px"` or `"44.5px"` into a finite, non-negative `f32`.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn parse_css_px(raw: &str) -> f32 {
    let trimmed = raw.trim();
    let numeric = trimmed.strip_suffix("px").unwrap_or(trimmed).trim();
    let Ok(value) = numeric.parse::<f32>() else {
        return 0.0;
    };

    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

/// Converts a browser root `<html>` computed font size in CSS pixels (default 16px) into a
/// clamped accessibility text scale factor.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn text_scale_from_root_font_size(px: f32) -> f32 {
    if px.is_finite() && px > 0.0 {
        clamp_system_text_scale(px / 16.0)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_text_scale_clamps_to_safe_bounds_and_rejects_bad_inputs() {
        assert_eq!(clamp_system_text_scale(1.0), 1.0);
        assert_eq!(clamp_system_text_scale(1.5), 1.5);
        assert_eq!(clamp_system_text_scale(0.5), 1.0);
        assert_eq!(clamp_system_text_scale(5.0), 2.25);
        assert_eq!(clamp_system_text_scale(f32::NAN), 1.0);
        assert_eq!(clamp_system_text_scale(f32::INFINITY), 1.0);
        assert_eq!(clamp_system_text_scale(-2.0), 1.0);
    }

    #[test]
    fn windows_registry_percent_and_spi_animation_flag_convert_cleanly() {
        assert_eq!(text_scale_from_registry_percent(100), 1.0);
        assert_eq!(text_scale_from_registry_percent(150), 1.5);
        assert_eq!(text_scale_from_registry_percent(300), 2.25);
        assert_eq!(text_scale_from_registry_percent(0), 1.0);
        assert_eq!(text_scale_from_registry_percent(80), 1.0);

        assert!(!reduced_motion_from_client_area_animation(true));
        assert!(reduced_motion_from_client_area_animation(false));
    }

    #[test]
    fn gtk_settings_ini_parses_animation_preference() {
        let disabled = "[Settings]\n# comment\ngtk-enable-animations = 0\n";
        let enabled = "[Settings]\ngtk-enable-animations=true\n";
        let missing = "[Settings]\ngtk-theme-name=Adwaita\n";

        assert_eq!(parse_gtk_enable_animations(disabled), Some(false));
        assert_eq!(parse_gtk_enable_animations(enabled), Some(true));
        assert_eq!(parse_gtk_enable_animations(missing), None);
    }

    #[test]
    fn css_pixel_parsing_and_root_font_scale_handle_valid_and_invalid_values() {
        assert_eq!(parse_css_px("44px"), 44.0);
        assert_eq!(parse_css_px(" 20.5px "), 20.5);
        assert_eq!(parse_css_px("0px"), 0.0);
        assert_eq!(parse_css_px("-10px"), 0.0);
        assert_eq!(parse_css_px("auto"), 0.0);

        assert_eq!(text_scale_from_root_font_size(16.0), 1.0);
        assert_eq!(text_scale_from_root_font_size(24.0), 1.5);
        assert_eq!(text_scale_from_root_font_size(48.0), 2.25);
        assert_eq!(text_scale_from_root_font_size(12.0), 1.0);
        assert_eq!(text_scale_from_root_font_size(0.0), 1.0);
    }
}

//! Windows accessibility preference probes:
//! - Reduced motion via `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)`.
//! - Dynamic text scale via `HKCU\Software\Microsoft\Accessibility\TextScaleFactor`.

use crate::probe::a11y::{
    reduced_motion_from_client_area_animation, text_scale_from_registry_percent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};

fn read_reduced_motion() -> bool {
    let mut animations_enabled: i32 = 1;

    // SAFETY: `animations_enabled` is a valid `BOOL`-sized out-pointer for
    // `SPI_GETCLIENTAREAANIMATION`.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut animations_enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };

    if ok.is_ok() {
        reduced_motion_from_client_area_animation(animations_enabled != 0)
    } else {
        false
    }
}

fn read_text_scale() -> f32 {
    let key: Vec<u16> = "Software\\Microsoft\\Accessibility\0"
        .encode_utf16()
        .collect();
    let name: Vec<u16> = "TextScaleFactor\0".encode_utf16().collect();
    let mut value: u32 = 100;
    let mut size = std::mem::size_of::<u32>() as u32;

    // SAFETY: `key` and `name` are NUL-terminated UTF-16 strings, and `value` holds `size` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };

    if status == 0 {
        text_scale_from_registry_percent(value)
    } else {
        1.0
    }
}

pub(super) fn init() {
    let _ = super::set_reduced_motion(read_reduced_motion());
    let _ = super::set_text_scale(read_text_scale());
}

pub(super) fn refresh() {
    let reduced = read_reduced_motion();
    if super::set_reduced_motion(reduced) {
        super::notify_reduced_motion(reduced);
    }

    let scale = read_text_scale();
    if super::set_text_scale(scale) {
        super::notify_text_scale(scale);
    }
}

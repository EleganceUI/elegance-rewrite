//! What the frame of a window is, as winit is asked for it, together with window background
//! colour, system colour scheme, and macOS traffic-light controls.

pub(in crate::windowing) mod a11y_prefs;
pub(in crate::windowing) mod background;
pub(in crate::windowing) mod color_scheme;
pub(in crate::windowing) mod controls;
pub(in crate::windowing) mod moving;
pub(in crate::windowing) mod safe_area;

use crate::{TitleBar, WindowDesc};
use winit::window::WindowAttributes;

/// Whether the window system draws the frame of the window: a window with no title bar has none
/// anywhere but on macOS, where it keeps its edges and its shadow, and has its title and buttons taken
/// off by the attributes that `apply` sets.
pub fn framed(title_bar: TitleBar) -> bool {
    title_bar != TitleBar::Hidden || cfg!(target_os = "macos")
}

/// The attributes of a window for what its description says of its frame and of what shows
/// through it. A material is not drawn by this platform yet: the window is as it is without one.
pub fn apply(attributes: WindowAttributes, desc: &WindowDesc) -> WindowAttributes {
    let attributes = attributes
        .with_decorations(framed(desc.title_bar))
        .with_transparent(desc.transparent);

    system_frame(attributes, desc)
}

#[cfg(target_os = "macos")]
fn system_frame(attributes: WindowAttributes, desc: &WindowDesc) -> WindowAttributes {
    use winit::platform::macos::WindowAttributesExtMacOS;

    match desc.title_bar {
        TitleBar::System => attributes,
        // The content goes under a title bar that cannot be seen, and the controls of the system stay
        // over it; with Hidden they are taken off too.
        TitleBar::Integrated | TitleBar::Hidden => attributes
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_fullsize_content_view(true)
            .with_titlebar_buttons_hidden(desc.title_bar == TitleBar::Hidden),
    }
}

#[cfg(windows)]
fn system_frame(attributes: WindowAttributes, desc: &WindowDesc) -> WindowAttributes {
    use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};

    if desc.transparent {
        return background::see_through(attributes);
    }

    // A window with no frame keeps its shadow and its round corners, as in the C++.
    if desc.title_bar == TitleBar::Hidden {
        attributes
            .with_undecorated_shadow(true)
            .with_corner_preference(CornerPreference::Round)
    } else {
        attributes
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn system_frame(attributes: WindowAttributes, _: &WindowDesc) -> WindowAttributes {
    attributes
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::window::Window;

    #[test]
    fn only_a_window_with_no_title_bar_has_no_frame_and_macos_keeps_it() {
        assert!(framed(TitleBar::System));
        assert!(framed(TitleBar::Integrated));
        assert_eq!(framed(TitleBar::Hidden), cfg!(target_os = "macos"));
    }

    #[test]
    fn what_a_window_says_of_its_frame_and_of_seeing_through_reaches_the_attributes() {
        let attributes = |desc: &WindowDesc| apply(Window::default_attributes(), desc);
        let plain = attributes(&WindowDesc::default());

        assert!(plain.decorations);
        assert!(!plain.transparent);

        let hidden = attributes(&WindowDesc {
            title_bar: TitleBar::Hidden,
            transparent: true,
            ..WindowDesc::default()
        });

        assert_eq!(hidden.decorations, cfg!(target_os = "macos"));
        assert!(hidden.transparent);
    }
}

//! macOS accessibility preference probes:
//! - Reduced motion via `NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion` and
//!   live updates via `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification`.
//! - Dynamic text scale defaults to `1.0` on desktop macOS.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSString};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

static OBSERVER_INSTALLED: AtomicBool = AtomicBool::new(false);

fn read_reduced_motion() -> bool {
    // SAFETY: `NSWorkspace.sharedWorkspace` is a standard AppKit singleton returning a `BOOL` for
    // `accessibilityDisplayShouldReduceMotion`.
    unsafe {
        let workspace: Option<Retained<AnyObject>> =
            msg_send![class!(NSWorkspace), sharedWorkspace];
        let Some(workspace) = workspace else {
            return false;
        };
        let reduced: Bool = msg_send![&workspace, accessibilityDisplayShouldReduceMotion];

        reduced.as_bool()
    }
}

pub(super) fn init() {
    let _ = super::set_reduced_motion(read_reduced_motion());
    let _ = super::set_text_scale(1.0);

    if OBSERVER_INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }

    // Observe `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification` on the workspace
    // notification center so live toggles in System Settings emit `ReducedMotionChanged`.
    unsafe {
        let workspace: Option<Retained<AnyObject>> =
            msg_send![class!(NSWorkspace), sharedWorkspace];
        let Some(workspace) = workspace else {
            return;
        };
        let center: Option<Retained<NSNotificationCenter>> =
            msg_send![&workspace, notificationCenter];
        let Some(center) = center else {
            return;
        };
        let name =
            NSString::from_str("NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification");
        let block = RcBlock::new(|_: NonNull<NSNotification>| {
            refresh();
        });
        let observer =
            center.addObserverForName_object_queue_usingBlock(Some(&name), None, None, &block);

        // Intentionally kept for the lifetime of the process (installed once).
        std::mem::forget(observer);
    }
}

pub(super) fn refresh() {
    let reduced = read_reduced_motion();
    if super::set_reduced_motion(reduced) {
        super::notify_reduced_motion(reduced);
    }
}

//! Receiving macOS open-URL and open-file events (`application:openURLs:` and
//! `application:openFiles:`) by attaching methods to winit's `NSApplication` delegate.

use super::Wake;
use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSString};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use winit::event_loop::EventLoopProxy;

thread_local! {
    static PROXY: RefCell<Option<EventLoopProxy<Wake>>> = const { RefCell::new(None) };
}

type OpenUrlsFn = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject);
type OpenFilesFn = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject);

/// Installs the macOS `NSApplicationDelegate` hooks that forward open-URL and open-file requests
/// into the event loop.
pub(super) fn install(proxy: EventLoopProxy<Wake>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };

    PROXY.with(|slot| *slot.borrow_mut() = Some(proxy));

    let Some(delegate) = NSApplication::sharedApplication(mtm).delegate() else {
        return;
    };
    let class: &AnyClass = AnyObject::class((*delegate).as_ref());

    // SAFETY: Both signatures match AppKit's `NSApplicationDelegate` methods (`v@:@@`).
    // `class_addMethod` is a no-op if the method was already added on an earlier run.
    unsafe {
        let _ = class_addMethod(
            class as *const AnyClass as *mut AnyClass,
            sel!(application:openURLs:),
            std::mem::transmute::<OpenUrlsFn, Imp>(open_urls),
            c"v@:@@".as_ptr(),
        );
        let _ = class_addMethod(
            class as *const AnyClass as *mut AnyClass,
            sel!(application:openFiles:),
            std::mem::transmute::<OpenFilesFn, Imp>(open_files),
            c"v@:@@".as_ptr(),
        );
    }
}

extern "C-unwind" fn open_urls(
    _delegate: *mut AnyObject,
    _selector: Sel,
    _app: *mut AnyObject,
    urls: *mut AnyObject,
) {
    // Neither callback reuses AppKit's objects after catching a panic.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if urls.is_null() {
            return;
        }

        // SAFETY: AppKit passes a valid `NSArray<NSURL>` to `application:openURLs:`.
        let list: &NSArray<AnyObject> = unsafe { &*(urls as *const NSArray<AnyObject>) };
        let mut opened_urls = Vec::new();
        let mut opened_files = Vec::new();

        for item in list.iter() {
            // SAFETY: Each element in the array is an `NSURL`.
            let is_file: Bool = unsafe { msg_send![&item, isFileURL] };

            if is_file.as_bool() {
                // SAFETY: `NSURL::path` returns an optional `NSString`.
                let path: Option<Retained<NSString>> = unsafe { msg_send![&item, path] };

                if let Some(path) = path {
                    opened_files.push(PathBuf::from(path.to_string()));
                }
            } else {
                // SAFETY: `NSURL::absoluteString` returns an optional `NSString`.
                let absolute: Option<Retained<NSString>> =
                    unsafe { msg_send![&item, absoluteString] };

                if let Some(absolute) = absolute {
                    opened_urls.push(absolute.to_string());
                }
            }
        }

        PROXY.with(|slot| {
            if let Some(proxy) = slot.borrow().as_ref() {
                if !opened_urls.is_empty() {
                    let _ = proxy.send_event(Wake::OpenUrls(opened_urls));
                }
                if !opened_files.is_empty() {
                    let _ = proxy.send_event(Wake::OpenFiles(opened_files));
                }
            }
        });
    }));
}

extern "C-unwind" fn open_files(
    _delegate: *mut AnyObject,
    _selector: Sel,
    app: *mut AnyObject,
    filenames: *mut AnyObject,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !filenames.is_null() {
            // SAFETY: AppKit passes a valid `NSArray<NSString>` to `application:openFiles:`.
            let list: &NSArray<NSString> = unsafe { &*(filenames as *const NSArray<NSString>) };
            let files: Vec<PathBuf> = list
                .iter()
                .map(|name| PathBuf::from(name.to_string()))
                .collect();

            if !files.is_empty() {
                PROXY.with(|slot| {
                    if let Some(proxy) = slot.borrow().as_ref() {
                        let _ = proxy.send_event(Wake::OpenFiles(files));
                    }
                });
            }
        }

        if !app.is_null() {
            // SAFETY: `NSApplicationDelegateReplySuccess` is `0`.
            unsafe {
                let _: () = msg_send![app, replyToOpenOrPrint: 0usize];
            }
        }
    }));
}

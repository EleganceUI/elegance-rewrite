//! Files and text dragged from outside the page and dropped on the canvas of a window.
//!
//! The browser tells what a drag carries only when it is dropped, and gives a file's bytes and name but no path, and
//! the bytes only as they are read. So the drag is told as it goes (where it is), and its drop once the files are
//! read: each is kept with the files that were given (`desktop::keep_given_file`) under a path of its own, which the
//! drop tells as a desktop tells a file's path, and which `desktop::read_file` reads.

use super::shared::Shared;
use crate::desktop::{KEPT_BYTES, keep_given_file};
use crate::{DropEvent, Event, InputEvent, WindowId};
use elg_core::log_warning;
use std::rc::Rc;
use web_sys::DragEvent;

/// Lets the browser drop on the canvas (it drops only where `dragover` is kept from what it does) as a copy.
pub(super) fn allow_drop(event: &DragEvent) {
    event.prevent_default();

    if let Some(data) = event.data_transfer() {
        data.set_drop_effect("copy");
    }
}

/// What payload kinds (files, text) a browser drag event reports via `DataTransfer.types` and
/// `DataTransfer.items` before the drop occurs.
pub(super) fn payload_kinds(event: &DragEvent) -> (bool, bool) {
    let Some(data) = event.data_transfer() else {
        return (false, false);
    };

    let types_array = data.types();
    let types: Vec<String> = (0..types_array.length())
        .filter_map(|index| types_array.get(index).as_string())
        .collect();
    let type_refs: Vec<&str> = types.iter().map(String::as_str).collect();

    let items_list = data.items();
    let items: Vec<(String, String)> = (0..items_list.length())
        .filter_map(|index| items_list.get(index))
        .map(|item| (item.kind(), item.type_()))
        .collect();
    let item_refs: Vec<(&str, &str)> = items
        .iter()
        .map(|(kind, mime)| (kind.as_str(), mime.as_str()))
        .collect();

    crate::web::translate::drop_kinds_from_dom(&type_refs, &item_refs)
}

/// What a drop at `position` carries, told once its files are read.
pub(super) fn dropped(
    event: &DragEvent,
    position: (f32, f32),
    shared: Rc<Shared>,
    window: WindowId,
) {
    event.prevent_default();

    let Some(data) = event.data_transfer() else {
        shared.push(Event::Input {
            window,
            event: InputEvent::Drop(DropEvent::Cancelled),
        });

        return;
    };
    let text = data
        .get_data("text/plain")
        .ok()
        .filter(|text| !text.is_empty());
    let files: Vec<web_sys::File> = data
        .files()
        .map(|list| (0..list.length()).filter_map(|at| list.get(at)).collect())
        .unwrap_or_default();

    wasm_bindgen_futures::spawn_local(async move {
        let mut events = vec![DropEvent::Begin, DropEvent::Position(position)];

        for file in files {
            if let Some(path) = read(&file).await {
                events.push(DropEvent::File(path));
            }
        }

        if let Some(text) = text {
            events.push(DropEvent::Text(text));
        }

        events.push(DropEvent::Complete);

        for event in events {
            shared.push(Event::Input {
                window,
                event: InputEvent::Drop(event),
            });
        }
    });
}

/// Reads `file` and keeps it: the path it is read by, or none for one that is too large or cannot be read.
async fn read(file: &web_sys::File) -> Option<std::path::PathBuf> {
    let name = file.name();

    if file.size() > KEPT_BYTES as f64 {
        log_warning(&format!(
            "drop: \"{name}\" is larger than the files a page keeps, and is left out"
        ));

        return None;
    }

    let Ok(buffer) = wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await else {
        log_warning(&format!(
            "drop: \"{name}\" could not be read, and is left out"
        ));

        return None;
    };

    keep_given_file(&name, js_sys::Uint8Array::new(&buffer).to_vec())
}

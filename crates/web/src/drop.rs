//! Browser file drag-and-drop bridge.
//!
//! `gpui-fast-web` cancels `dragover` and `drop` on the canvas without
//! dispatching `FileDropEvent`, because browsers only expose dropped files as
//! `File` objects rather than filesystem paths. This module captures those DOM
//! events on `window`, reads each file's bytes, and forwards them to the shell
//! through [`tcode_client::host::ClientHost::dropped_files`].

use tcode_client::host::{DroppedEntry, DroppedFiles, PickedFile};
use tcode_core::attachments::MAX_UPLOAD_BYTES;
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};

use crate::host::{js_error, window};

enum PendingDrop {
    Directory(String),
    File(web_sys::File),
}

pub(crate) fn install(canvas_id: String, sender: async_channel::Sender<DroppedFiles>) {
    let dragover = Closure::<dyn FnMut(web_sys::DragEvent)>::new(|event: web_sys::DragEvent| {
        let Some(transfer) = event.data_transfer() else {
            return;
        };
        if !carries_files(&transfer) {
            return;
        }
        event.prevent_default();
        transfer.set_drop_effect("copy");
    });

    let drop = Closure::<dyn FnMut(web_sys::DragEvent)>::new(move |event: web_sys::DragEvent| {
        let Some(transfer) = event.data_transfer() else {
            return;
        };
        // Browsers clear DataTransfer once the drop handler returns, so collect
        // every File handle synchronously before yielding to read their bytes.
        let pending = collect_pending(&transfer);
        if pending.is_empty() {
            return;
        }
        event.prevent_default();
        let position = drop_position(&event, &canvas_id);
        let sender = sender.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let mut entries = Vec::with_capacity(pending.len());
            for item in pending {
                entries.push(read_pending(item).await);
            }
            let _ = sender.try_send(DroppedFiles { position, entries });
        });
    });

    let window = window();
    // Capture so `dropEffect` is set and files are collected before canvas
    // listeners run.
    let _ = window.add_event_listener_with_callback_and_bool(
        "dragover",
        dragover.as_ref().unchecked_ref(),
        true,
    );
    let _ = window.add_event_listener_with_callback_and_bool(
        "drop",
        drop.as_ref().unchecked_ref(),
        true,
    );
    dragover.forget();
    drop.forget();
}

fn carries_files(transfer: &web_sys::DataTransfer) -> bool {
    transfer
        .types()
        .iter()
        .any(|entry| entry.as_string().as_deref() == Some("Files"))
}

fn collect_pending(transfer: &web_sys::DataTransfer) -> Vec<PendingDrop> {
    let mut pending = Vec::new();
    let items = transfer.items();
    for index in 0..items.length() {
        let Some(item) = items.get(index) else {
            continue;
        };
        if item.kind() != "file" {
            continue;
        }
        if let Some(dir_name) = directory_name(&item) {
            pending.push(PendingDrop::Directory(dir_name));
            continue;
        }
        if let Ok(Some(file)) = item.get_as_file() {
            pending.push(PendingDrop::File(file));
        }
    }
    if !pending.is_empty() {
        return pending;
    }
    if let Some(files) = transfer.files() {
        for index in 0..files.length() {
            if let Some(file) = files.item(index) {
                pending.push(PendingDrop::File(file));
            }
        }
    }
    pending
}

/// Detect a dropped directory via `DataTransferItem.webkitGetAsEntry()` without
/// relying on unstable `web-sys` filesystem entry bindings.
fn directory_name(item: &web_sys::DataTransferItem) -> Option<String> {
    let get_entry = js_sys::Reflect::get(item, &JsValue::from_str("webkitGetAsEntry"))
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let entry = get_entry.call0(item).ok()?;
    if entry.is_null() || entry.is_undefined() {
        return None;
    }
    let is_dir = js_sys::Reflect::get(&entry, &JsValue::from_str("isDirectory"))
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if !is_dir {
        return None;
    }
    let name = js_sys::Reflect::get(&entry, &JsValue::from_str("name"))
        .ok()
        .and_then(|value| value.as_string())
        .filter(|name| !name.is_empty())
        .or_else(|| {
            item.get_as_file()
                .ok()
                .flatten()
                .map(|file| file.name())
                .filter(|name| !name.is_empty())
        })
        .unwrap_or_else(|| "folder".to_owned());
    Some(name)
}

async fn read_pending(item: PendingDrop) -> DroppedEntry {
    match item {
        PendingDrop::Directory(name) => DroppedEntry::Directory { name },
        PendingDrop::File(file) => {
            let name = file.name();
            if file.size() > MAX_UPLOAD_BYTES as f64 {
                return DroppedEntry::TooLarge { name };
            }
            match wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await {
                Ok(buffer) => DroppedEntry::File(PickedFile {
                    name,
                    mime: file.type_(),
                    bytes: js_sys::Uint8Array::new(&buffer).to_vec(),
                }),
                Err(error) => DroppedEntry::Unreadable {
                    name,
                    error: js_error(error),
                },
            }
        }
    }
}

fn drop_position(event: &web_sys::DragEvent, canvas_id: &str) -> Option<(f32, f32)> {
    let document = window().document()?;
    let canvas = document.get_element_by_id(canvas_id)?;
    let rect = canvas.get_bounding_client_rect();
    Some((
        (f64::from(event.client_x()) - rect.left()) as f32,
        (f64::from(event.client_y()) - rect.top()) as f32,
    ))
}

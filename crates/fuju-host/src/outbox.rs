use std::fs::{self, OpenOptions};

use serde::Deserialize;
use serde_json::{Value, json};
use tcode_client::host::ClientHost;
use tcode_client::outbox::{Entry, MAX_BYTES, MAX_ITEMS, storage_error};
use tcode_protocol::{Command, ProtocolError};

use tcode_traverse::NativeClientHost;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Edit {
    List,
    Put { key: String, command: Box<Command> },
    Retire { key: String },
}

pub fn update_outbox(
    client: &NativeClientHost,
    host_id: &str,
    request: Value,
) -> Result<Value, ProtocolError> {
    let edit: Edit = serde_json::from_value(request).map_err(storage_error)?;
    if host_id.is_empty() || host_id.len() > 128 {
        return Err(storage_error("Invalid outbox machine id"));
    }
    if let Edit::Put { command, .. } = &edit
        && (!command.requires_delivery_key() || command.contains_secret())
    {
        return Ok(json!({"saved":false}));
    }
    let store = client
        .outbox_storage(host_id)
        .ok_or_else(|| storage_error("Outbox unavailable"))?;
    let data_dir = tcode_services::store::data_dir().map_err(storage_error)?;
    fs::create_dir_all(&data_dir).map_err(storage_error)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data_dir.join("outbox.lock"))
        .map_err(storage_error)?;
    lock.lock().map_err(storage_error)?;
    let mut entries = store.load()?;
    match edit {
        Edit::List => Ok(json!({"entries":entries})),
        Edit::Retire { key } => {
            let old_len = entries.len();
            entries.retain(|entry| entry.key != key);
            if entries.len() != old_len {
                store.save(&entries)?;
            }
            Ok(json!({}))
        }
        Edit::Put { key, command } => {
            if key.is_empty() {
                return Err(storage_error("Empty delivery key"));
            }
            if let Some(entry) = entries.iter().find(|entry| entry.key == key) {
                if entry.command != *command {
                    return Err(storage_error("Delivery key is already in use"));
                }
                return Ok(json!({"saved":true}));
            }
            entries.push(Entry {
                key,
                command: *command,
            });
            if entries.len() > MAX_ITEMS
                || serde_json::to_vec(&entries).map_err(storage_error)?.len() > MAX_BYTES
            {
                return Err(ProtocolError::new("outbox_full", "Outbox limit reached"));
            }
            store.save(&entries)?;
            Ok(json!({"saved":true}))
        }
    }
}

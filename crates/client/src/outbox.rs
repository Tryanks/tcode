use serde::{Deserialize, Serialize};
use tcode_protocol::{Command, ProtocolError};

pub const MAX_ITEMS: usize = 256;
pub const MAX_BYTES: usize = 8 * 1024 * 1024;

pub trait Storage: Send + Sync + 'static {
    fn load(&self) -> Result<Restored, ProtocolError>;
    fn save(&self, entries: &[Entry]) -> Result<(), ProtocolError>;
    fn set_aside(&self, unreadable: &[serde_json::Value]) -> Result<(), ProtocolError>;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub key: String,
    pub command: Command,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Restored {
    pub entries: Vec<Entry>,
    pub unreadable: Vec<serde_json::Value>,
}

impl Restored {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.unreadable.is_empty()
    }
}

pub fn read(stored: &[u8]) -> Result<Restored, ProtocolError> {
    let rows: Vec<serde_json::Value> = serde_json::from_slice(stored).map_err(storage_error)?;
    let mut restored = Restored::default();
    for row in rows {
        match Entry::deserialize(&row) {
            Ok(entry) => restored.entries.push(entry),
            Err(_) => restored.unreadable.push(row),
        }
    }
    Ok(restored)
}

pub fn set_aside(
    earlier: Option<&[u8]>,
    unreadable: &[serde_json::Value],
) -> Result<Vec<u8>, ProtocolError> {
    let mut kept: Vec<serde_json::Value> = earlier
        .and_then(|earlier| serde_json::from_slice(earlier).ok())
        .unwrap_or_default();
    kept.extend(unreadable.iter().cloned());
    serde_json::to_vec(&kept).map_err(storage_error)
}

pub fn storage_error(error: impl std::fmt::Display) -> ProtocolError {
    ProtocolError::new("outbox_storage", error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_another_version_wrote_is_set_aside_and_the_rest_still_load() {
        let teleport = serde_json::json!({"key": "k2", "command": {"type": "teleport", "content": {"to": "mars"}}});
        let stored = serde_json::json!([
            {"key": "k1", "command": {"type": "shutdown_all_and_flush"}},
            teleport,
        ]);
        let restored = read(stored.to_string().as_bytes()).unwrap();
        assert_eq!(
            restored
                .entries
                .iter()
                .map(|entry| entry.key.as_str())
                .collect::<Vec<_>>(),
            ["k1"]
        );
        assert_eq!(restored.unreadable, std::slice::from_ref(&teleport));
        let earlier = serde_json::json!([{"key": "k0"}]).to_string();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                &set_aside(Some(earlier.as_bytes()), &restored.unreadable).unwrap()
            )
            .unwrap(),
            serde_json::json!([{"key": "k0"}, teleport])
        );
    }
}

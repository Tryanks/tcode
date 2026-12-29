use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use agent::JsonValueExt as _;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::Value;

use super::{UsageRecord, UsageTokens, open_database};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    role: Option<String>,
    #[serde(rename = "sessionID")]
    session_id: Option<String>,
    #[serde(rename = "providerID")]
    provider_id: Option<String>,
    #[serde(rename = "modelID")]
    model_id: Option<String>,
    model: Value,
    path: Value,
    time: Value,
    cost: Option<f64>,
    tokens: Value,
}

impl Message {
    fn usage(self, created: Option<u64>) -> Option<UsageRecord> {
        if self.role.as_deref().is_some_and(|role| role != "assistant") {
            return None;
        }
        let reasoning = self.tokens.u64_at("reasoning");
        let output = match (self.tokens.u64_at("output"), reasoning) {
            (Some(output), Some(reasoning)) => Some(output.saturating_add(reasoning)),
            (output, reasoning) => output.or(reasoning),
        };
        let mut record = UsageRecord {
            timestamp_ms: self.time.u64_at("created").or(created)?,
            session_id: self.session_id,
            cwd: self.path.non_empty_str("cwd").map(PathBuf::from),
            model: self
                .model
                .first_str(&["id", "modelID"])
                .map(str::to_owned)
                .or(self.model_id),
            model_provider: self
                .model
                .non_empty_owned("providerID")
                .or(self.provider_id),
            reported_cost_usd: self.cost,
            tokens: UsageTokens {
                uncached_input: self.tokens.u64_at("input"),
                cache_read: self.tokens.u64_ptr("/cache/read"),
                cache_write: self.tokens.u64_ptr("/cache/write"),
                output,
                reasoning,
                ..Default::default()
            },
            ..Default::default()
        };
        record.dedupe_key = serde_json::to_string(&(
            record.timestamp_ms,
            &record.model_provider,
            &record.model,
            record.tokens,
        ))
        .ok()?;
        Some(record)
    }
}

pub(super) fn read(path: &Path) -> io::Result<Vec<UsageRecord>> {
    if path.extension().is_some_and(|ext| ext == "json") {
        let message: Message =
            serde_json::from_slice(&std::fs::read(path)?).map_err(io::Error::other)?;
        return Ok(message.usage(None).into_iter().collect());
    }
    database(&mut open_database(path)?).map_err(io::Error::other)
}

fn database(db: &mut Connection) -> rusqlite::Result<Vec<UsageRecord>> {
    let tx = db.transaction()?;
    let mut seen = HashSet::new();
    let mut records = Vec::new();
    let mut found = false;
    for (messages, sessions, filter, directory) in [
        (
            "session_message",
            "session_v2",
            "WHERE m.type IN ('assistant','compaction')",
            "coalesce((SELECT json_extract(change.data, '$.previous.location.directory')
                       FROM session_message change
                       WHERE change.session_id = m.session_id AND change.type = 'location-switched'
                         AND change.seq > m.seq AND json_valid(change.data)
                       ORDER BY change.seq LIMIT 1), s.directory)",
        ),
        ("message", "session", "", "s.directory"),
    ] {
        if !tx.table_exists(None, messages)? {
            continue;
        }
        found = true;
        let sql = format!(
            "SELECT m.id, m.session_id, m.time_created, m.data, {directory}, s.time_created
             FROM {messages} m LEFT JOIN {sessions} s ON s.id = m.session_id {filter}"
        );
        let mut query = tx.prepare(&sql)?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            if seen.contains(&id) {
                continue;
            }
            let data = row.get_ref(3)?.as_str()?;
            let Ok(message) = serde_json::from_str::<Message>(data) else {
                continue;
            };
            let Some(mut record) = message.usage(row.get(2)?) else {
                continue;
            };
            seen.insert(id.clone());
            record.session_id = row.get(1)?;
            if record.cwd.is_none() {
                record.cwd = row.get::<_, Option<String>>(4)?.map(PathBuf::from);
            }
            let copied = row
                .get::<_, Option<u64>>(5)?
                .is_some_and(|start| record.timestamp_ms < start);
            records.push((record, copied, id));
        }
    }
    if !found {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    records.sort_unstable_by(|(r, copied, id), (s, other, key)| {
        (r.timestamp_ms, copied, id).cmp(&(s.timestamp_ms, other, key))
    });
    let mut unique: Vec<UsageRecord> = Vec::new();
    for (mut record, copied, id) in records {
        if unique
            .iter()
            .rev()
            .take_while(|r| r.timestamp_ms == record.timestamp_ms)
            .any(|r| r.dedupe_key == record.dedupe_key)
        {
            if copied {
                continue;
            }
            record.dedupe_key = id;
        }
        unique.push(record);
    }
    Ok(unique)
}

pub(super) fn free_model(record: &UsageRecord) -> bool {
    let model = record.model.as_deref().unwrap_or_default();
    match record.model_provider.as_deref() {
        Some("opencode") => model == "big-pickle" || model.ends_with("-free"),
        Some("opencode-go") => model == "beam-contributor" || model.ends_with("-free"),
        _ => false,
    }
}

#[cfg(test)]
#[test]
fn migration_and_forks_keep_one_charge_and_compaction_spend() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("fixtures/opencode.sql"))
        .unwrap();
    let records = database(&mut db).unwrap();
    let [migrated, compaction, original, before_switch] = records.as_slice() else {
        panic!("expected four distinct OpenCode requests")
    };
    assert_eq!(migrated.tokens.output, Some(52));
    assert_eq!(migrated.tokens.reasoning, Some(21));
    assert_eq!(migrated.reported_cost_usd, Some(0.0));
    assert_eq!(compaction.tokens.uncached_input, Some(686));
    assert_eq!(compaction.tokens.cache_read, Some(9600));
    assert_eq!(original.session_id.as_deref(), Some("parent"));
    assert_eq!(original.cwd.as_deref(), Some(Path::new("/project")));
    assert_eq!(original.model.as_deref(), Some("deepseek-v4.1-flash-free"));
    assert_eq!(original.model_provider.as_deref(), Some("opencode"));
    assert_eq!(before_switch.cwd.as_deref(), Some(Path::new("/previous")));
    db.execute("DELETE FROM session_message WHERE id = 'c'", [])
        .unwrap();
    let remaining = database(&mut db).unwrap();
    assert_eq!(remaining[2].dedupe_key, original.dedupe_key);
}

use std::io;
use std::path::{Path, PathBuf};

use agent::JsonValueExt as _;
use serde_json::Value;

use super::{UsageRecord, UsageTokens, lines, timestamp_ms};

pub(super) fn read(path: &Path) -> io::Result<Vec<UsageRecord>> {
    let mut records = Vec::new();
    let mut session = None;
    let mut cwd = None;
    lines(path, |line| {
        if session.is_some() && memchr::memmem::find(line, b"\"usage\"").is_none() {
            return;
        }
        let Ok(entry) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if entry.str_at("type") == Some("session") {
            session = entry.non_empty_owned("id");
            cwd = entry.non_empty_str("cwd").map(PathBuf::from);
        } else if let Some(mut record) = usage(&entry) {
            record.session_id = session.clone();
            record.cwd = cwd.clone();
            records.push(record);
        }
    })?;
    Ok(records)
}

fn usage(entry: &Value) -> Option<UsageRecord> {
    let message = match entry.str_at("type")? {
        "message"
            if matches!(
                entry.str_ptr("/message/role"),
                Some("assistant" | "toolResult")
            ) =>
        {
            &entry["message"]
        }
        "usage" | "branch_summary" | "compaction" => entry,
        _ => return None,
    };
    let usage = message.get("usage")?;
    let timestamp_ms = message
        .u64_at("timestamp")
        .or_else(|| timestamp_ms(entry.str_at("timestamp")?))?;
    let id = entry
        .non_empty_str("id")
        .or_else(|| message.non_empty_str("responseId"))?;
    Some(UsageRecord {
        timestamp_ms,
        dedupe_key: format!("{timestamp_ms}:{id}"),
        model: message
            .non_empty_owned("responseModel")
            .or_else(|| message.non_empty_owned("model")),
        model_provider: message.non_empty_owned("provider"),
        reported_cost_usd: usage.pointer("/cost/total").and_then(Value::as_f64),
        tokens: UsageTokens {
            uncached_input: usage.u64_at("input"),
            cache_read: usage.u64_at("cacheRead"),
            cache_write: usage.u64_at("cacheWrite"),
            cache_write_1h: usage.u64_at("cacheWrite1h"),
            output: usage.u64_at("output"),
            reasoning: usage.u64_at("reasoning"),
        },
        ..Default::default()
    })
}

#[cfg(test)]
#[test]
fn assistant_usage_includes_thinking_in_output() {
    let records = read(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/usage/fixtures/pi.jsonl"
    )))
    .unwrap();
    let [record] = records.as_slice() else {
        panic!("expected one pi reply")
    };
    assert_eq!(record.session_id.as_deref(), Some("s"));
    assert_eq!(record.cwd.as_deref(), Some(Path::new("/project")));
    assert_eq!(record.model.as_deref(), Some("k3"));
    assert_eq!(record.reported_cost_usd, Some(0.005691));
    assert_eq!(
        record.tokens,
        UsageTokens {
            uncached_input: Some(274),
            cache_read: Some(1280),
            cache_write: Some(0),
            cache_write_1h: Some(0),
            output: Some(299),
            reasoning: Some(143),
        }
    );
}

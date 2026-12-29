use std::io;
use std::path::{Path, PathBuf};

use agent::JsonValueExt as _;
use serde::Deserialize;
use serde_json::Value;

use super::{UsageRecord, UsageTokens, lines, timestamp_ms};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    r#type: String,
    timestamp: String,
    session_id: Option<String>,
    request_id: Option<String>,
    uuid: Option<String>,
    cwd: Option<PathBuf>,
    #[serde(rename = "costUSD")]
    cost_usd: Option<f64>,
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Value,
}

fn tokens(usage: &Value) -> UsageTokens {
    UsageTokens {
        uncached_input: usage.u64_at("input_tokens"),
        cache_read: usage.u64_at("cache_read_input_tokens"),
        cache_write: usage.u64_at("cache_creation_input_tokens"),
        cache_write_1h: usage.u64_ptr("/cache_creation/ephemeral_1h_input_tokens"),
        output: usage.u64_at("output_tokens"),
        reasoning: usage.u64_ptr("/output_tokens_details/thinking_tokens"),
    }
}

pub(super) fn read(path: &Path) -> io::Result<Vec<UsageRecord>> {
    let mut records = Vec::new();
    let marker = memchr::memmem::Finder::new(br#""usage""#);
    lines(path, |line| {
        if marker.find(line).is_none() {
            return;
        }
        let Ok(entry) = serde_json::from_slice::<Entry>(line) else {
            return;
        };
        let message = entry.message;
        if entry.r#type != "assistant" || message.model.as_deref() == Some("<synthetic>") {
            return;
        }
        let Some(timestamp_ms) = timestamp_ms(&entry.timestamp) else {
            return;
        };
        let id = message.id.as_deref().unwrap_or_default();
        let request = entry.request_id.as_deref().unwrap_or_default();
        let dedupe_key = if id.is_empty() && request.is_empty() {
            let session = entry.session_id.as_deref().unwrap_or_default();
            let event = entry.uuid.as_deref().unwrap_or(&entry.timestamp);
            format!("event:{session}:{event}")
        } else {
            format!("{id}:{request}")
        };
        let usage = &message.usage;
        let executor = UsageRecord {
            timestamp_ms,
            dedupe_key,
            session_id: entry.session_id,
            cwd: entry.cwd,
            model: message.model,
            speed: usage.non_empty_owned("speed"),
            reported_cost_usd: entry.cost_usd,
            tokens: tokens(usage),
            ..Default::default()
        };
        for (index, iteration) in usage.arr_slice("iterations").iter().enumerate() {
            if iteration.str_at("type") == Some("advisor_message")
                && iteration.str_at("model") != Some("<synthetic>")
            {
                records.push(UsageRecord {
                    dedupe_key: format!("{}:advisor:{index}", executor.dedupe_key),
                    model: iteration.non_empty_owned("model"),
                    reported_cost_usd: None,
                    tokens: tokens(iteration),
                    ..executor.clone()
                });
            }
        }
        if executor.tokens != UsageTokens::default() || executor.reported_cost_usd.is_some() {
            records.push(executor);
        }
    })?;
    Ok(records)
}

use std::io;
use std::path::{Path, PathBuf};

use agent::JsonValueExt as _;
use serde_json::Value;

use super::{UsageRecord, UsageTokens, lines, timestamp_ms};

pub(super) fn read(path: &Path) -> io::Result<Vec<UsageRecord>> {
    let mut records = Vec::new();
    let mut rollout = Rollout::default();
    let markers = [
        r#""token_count""#,
        r#""token_usage_record""#,
        r#""turn_context""#,
        r#""thread_settings_applied""#,
        r#""session_meta""#,
    ]
    .map(memchr::memmem::Finder::new);
    lines(path, |line| {
        if markers.iter().any(|marker| marker.find(line).is_some())
            && let Ok(entry) = serde_json::from_slice::<Value>(line)
            && let Some(record) = rollout.apply(&entry)
        {
            records.push(record);
        }
    })?;
    Ok(records)
}

#[derive(Default)]
struct Rollout {
    context: UsageRecord,
    fork_copy_ms: Option<u64>,
    has_request_records: bool,
    last_snapshot: Option<Value>,
}

impl Rollout {
    fn apply(&mut self, entry: &Value) -> Option<UsageRecord> {
        let payload = entry.get("payload")?;
        let timestamp = entry.str_at("timestamp").and_then(timestamp_ms);
        match (entry.str_at("type")?, payload.str_at("type")) {
            ("session_meta", _) if self.context.session_id.is_none() => {
                self.context.session_id = payload
                    .non_empty_owned("id")
                    .or_else(|| payload.non_empty_owned("session_id"));
                self.context.cwd = payload.non_empty_str("cwd").map(PathBuf::from);
                self.context.model_provider = payload.non_empty_owned("model_provider");
                if payload.str_at("forked_from_id").is_some()
                    || payload
                        .str_ptr("/source/subagent/thread_spawn/parent_thread_id")
                        .is_some()
                {
                    self.fork_copy_ms = timestamp;
                }
            }
            ("turn_context", _) => {
                self.has_request_records = false;
                if let Some(model) = payload.non_empty_owned("model") {
                    self.context.model = Some(model);
                }
                if let Some(cwd) = payload.non_empty_str("cwd") {
                    self.context.cwd = Some(cwd.into());
                }
            }
            ("event_msg", Some("thread_settings_applied")) => {
                self.context.speed = payload
                    .str_ptr("/thread_settings/service_tier")
                    .map(|tier| {
                        match tier {
                            "priority" => "fast",
                            "default" => "standard",
                            other => other,
                        }
                        .to_owned()
                    });
            }
            ("token_usage_record", _) => {
                let timestamp_ms = timestamp?;
                if let Some(thread) = payload.non_empty_str("thread_id") {
                    if self
                        .context
                        .session_id
                        .as_deref()
                        .is_some_and(|id| id != thread)
                    {
                        self.has_request_records = true;
                        return None;
                    }
                    self.fork_copy_ms = None;
                } else if self.copied(timestamp_ms) {
                    return None;
                }
                let usage = payload.get("usage")?;
                let tokens = tokens(usage)?;
                self.has_request_records = true;
                let session = self.context.session_id.as_deref().unwrap_or_default();
                let dedupe_key = match payload.non_empty_str("response_id") {
                    Some(id) => format!("{session}:{id}"),
                    None => format!("{session}:{timestamp_ms}:{}", tokens.total()),
                };
                return Some(UsageRecord {
                    timestamp_ms,
                    dedupe_key,
                    model: payload
                        .non_empty_owned("model")
                        .or_else(|| self.context.model.clone()),
                    tokens,
                    ..self.context.clone()
                });
            }
            ("event_msg", Some("token_count")) => {
                let timestamp_ms = timestamp?;
                let info = payload.get("info")?;
                let last = info.get("last_token_usage")?;
                let snapshot = info
                    .get("total_token_usage")
                    .filter(|v| !v.is_null())
                    .unwrap_or(last);
                let repeated = self.last_snapshot.as_ref() == Some(snapshot);
                self.last_snapshot = Some(snapshot.clone());
                if self.copied(timestamp_ms) || self.has_request_records || repeated {
                    return None;
                }
                let tokens = tokens(last)?;
                let session = self.context.session_id.as_deref().unwrap_or_default();
                let count = snapshot
                    .u64_at("total_tokens")
                    .unwrap_or_else(|| tokens.total());
                return Some(UsageRecord {
                    timestamp_ms,
                    dedupe_key: format!("{session}:{timestamp_ms}:{count}"),
                    tokens,
                    ..self.context.clone()
                });
            }
            _ => {}
        }
        None
    }

    fn copied(&mut self, timestamp_ms: u64) -> bool {
        let copied = self
            .fork_copy_ms
            .is_some_and(|last| timestamp_ms.saturating_sub(last) < 1000);
        self.fork_copy_ms = copied.then_some(timestamp_ms);
        copied
    }
}

fn tokens(usage: &Value) -> Option<UsageTokens> {
    let input = usage.u64_at("input_tokens")?;
    let output = usage.u64_at("output_tokens")?;
    let total = input.checked_add(output)?;
    let reasoning = usage.u64_at("reasoning_output_tokens");
    if total == 0
        || usage.u64_at("total_tokens").is_some_and(|n| n != total)
        || reasoning.is_some_and(|n| n > output)
    {
        return None;
    }
    let cache_read = usage.u64_at("cached_input_tokens");
    let cache_write = usage.u64_at("cache_write_input_tokens");
    let uncached = input
        .checked_sub(cache_read.unwrap_or_default())?
        .checked_sub(cache_write.unwrap_or_default())?;
    Some(UsageTokens {
        uncached_input: Some(uncached),
        cache_read,
        cache_write,
        cache_write_1h: None,
        output: Some(output),
        reasoning,
    })
}

#[cfg(test)]
#[test]
fn counts_requests_once_across_the_two_rollout_formats() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/usage/fixtures");
    let legacy = read(&fixtures.join("codex-legacy.jsonl")).unwrap();
    let [snapshot] = legacy.as_slice() else {
        panic!("a repeated cumulative snapshot is still one request")
    };
    assert_eq!(snapshot.model.as_deref(), Some("model-a"));
    assert_eq!(snapshot.speed, None);
    assert_eq!(snapshot.tokens.uncached_input, Some(1637));
    assert_eq!(snapshot.tokens.cache_read, Some(190336));
    assert_eq!(snapshot.tokens.output, Some(292));
    assert_eq!(snapshot.tokens.reasoning, Some(175));

    let modern = read(&fixtures.join("codex.jsonl")).unwrap();
    let [request] = modern.as_slice() else {
        panic!("the request ledger supersedes its context snapshot")
    };
    assert_eq!(request.timestamp_ms, 1767312003000);
    assert_eq!(request.session_id.as_deref(), Some("s"));
    assert_eq!(request.cwd.as_deref(), Some(Path::new("/repo")));
    assert_eq!(request.speed.as_deref(), Some("fast"));
    assert_eq!(request.tokens.uncached_input, Some(13431));
    assert_eq!(request.tokens.output, Some(82));
    assert_eq!(request.tokens.reasoning, Some(0));
}

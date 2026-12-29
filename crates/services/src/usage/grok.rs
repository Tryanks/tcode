use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use agent::{JsonValueExt as _, ProviderKind};
use serde_json::Value;
use tcode_core::settings::UsagePrice;

use super::{UsageRecord, UsageTokens, lines};

fn cost_usd(value: &Value) -> Option<f64> {
    value.u64_at("costUsdTicks").map(|n| n as f64 / 1e10)
}

fn usage(value: &Value) -> Option<UsageRecord> {
    let cache_read = value.u64_at("cachedReadTokens");
    let cache_write = value.u64_at("cacheCreationTokens");
    let input = value.u64_at("inputTokens");
    let output = value.u64_at("outputTokens");
    if ![input, cache_read, cache_write, output]
        .into_iter()
        .flatten()
        .any(|n| n > 0)
    {
        return None;
    }
    Some(UsageRecord {
        model_calls: value.u64_at("modelCalls"),
        reported_cost_usd: cost_usd(value),
        tokens: UsageTokens {
            uncached_input: input.map(|n| {
                n.saturating_sub(cache_read.unwrap_or_default())
                    .saturating_sub(cache_write.unwrap_or_default())
            }),
            cache_read,
            cache_write,
            output,
            reasoning: value.u64_at("reasoningTokens"),
            ..Default::default()
        },
        ..Default::default()
    })
}

fn models(totals: &Value) -> Vec<UsageRecord> {
    let mut records: Vec<_> = totals["modelUsage"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(model, value)| {
            Some(UsageRecord {
                model: Some(model.clone()),
                ..usage(value)?
            })
        })
        .collect();
    if records.is_empty() {
        records.extend(usage(totals));
    } else if let [record] = records.as_mut_slice() {
        record.model_calls = record.model_calls.or_else(|| totals.u64_at("modelCalls"));
        record.reported_cost_usd = record.reported_cost_usd.or_else(|| cost_usd(totals));
    } else if records.iter().all(|r| r.reported_cost_usd.is_none())
        && let Some(cost) = cost_usd(totals)
    {
        records.push(UsageRecord {
            reported_cost_usd: Some(cost),
            ..Default::default()
        });
    }
    records
}

fn session_cwd(path: &Path) -> Option<PathBuf> {
    let summary = path.with_file_name("summary.json");
    if !summary.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let summary: Value = serde_json::from_slice(&std::fs::read(summary).ok()?).ok()?;
    summary.str_ptr("/info/cwd").map(PathBuf::from)
}

pub(super) fn read(path: &Path) -> io::Result<Vec<UsageRecord>> {
    let cwd = session_cwd(path);
    let mut records = Vec::new();
    let marker = memchr::memmem::Finder::new(br#""turn_completed""#);
    let mut index = 0;
    lines(path, |line| {
        if marker.find(line).is_none() {
            return;
        }
        let Ok(entry) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let params = &entry["params"];
        let update = &params["update"];
        if update.str_at("sessionUpdate") != Some("turn_completed") {
            return;
        }
        let Some(timestamp_ms) = params.u64_ptr("/_meta/agentTimestampMs").or_else(|| {
            entry
                .u64_at("timestamp")
                .map(|n| if n < 1_000_000_000_000 { n * 1000 } else { n })
        }) else {
            return;
        };
        index += 1;
        let session = params.non_empty_str("sessionId");
        let id = params
            .str_ptr("/_meta/eventId")
            .or_else(|| update.non_empty_str("prompt_id"))
            .map(str::to_owned)
            .unwrap_or_else(|| index.to_string());
        for mut record in models(&update["usage"]) {
            let model = record.model.as_deref().unwrap_or_default();
            record.dedupe_key = format!(
                "{}:{timestamp_ms}:{id}:{model}",
                session.unwrap_or_default()
            );
            record.timestamp_ms = timestamp_ms;
            record.session_id = session.map(str::to_owned);
            record.cwd = cwd.clone();
            records.push(record);
        }
    })?;
    Ok(records)
}

#[derive(Default)]
pub(super) struct Turns {
    timestamp: u64,
    records: HashMap<String, Vec<(String, UsageRecord)>>,
}

impl Turns {
    pub fn push(
        &mut self,
        profile: String,
        record: UsageRecord,
        manual: impl Fn(&UsageRecord) -> Option<UsagePrice>,
        mut visit: impl FnMut(ProviderKind, String, UsageRecord),
    ) {
        if self.timestamp != record.timestamp_ms {
            self.flush(manual, &mut visit);
            self.timestamp = record.timestamp_ms;
        }
        let key = record
            .dedupe_key
            .strip_suffix(record.model.as_deref().unwrap_or_default())
            .unwrap_or(&record.dedupe_key);
        self.records
            .entry(key.to_owned())
            .or_default()
            .push((profile, record));
    }

    pub fn flush(
        &mut self,
        manual: impl Fn(&UsageRecord) -> Option<UsagePrice>,
        mut visit: impl FnMut(ProviderKind, String, UsageRecord),
    ) {
        for (_, mut rows) in self.records.drain() {
            if let Some(i) = rows.iter().position(|(_, r)| {
                r.model.is_none() && r.tokens.total() == 0 && r.reported_cost_usd.is_some()
            }) {
                let (profile, amount) = rows.swap_remove(i);
                if !rows
                    .iter()
                    .any(|(_, r)| manual(r).is_some() || r.reported_cost_usd.is_some())
                {
                    visit(ProviderKind::Grok, profile, amount);
                    for (_, r) in &mut rows {
                        r.reported_cost_usd = Some(0.0);
                    }
                }
            }
            for (profile, record) in rows {
                visit(ProviderKind::Grok, profile, record);
            }
        }
    }
}

#[cfg(test)]
#[test]
fn completed_turn_counts_its_models_once_and_excludes_cached_input() {
    let records = read(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/usage/fixtures/grok.jsonl"
    )))
    .unwrap();
    let [record] = records.as_slice() else {
        panic!("expected a single turn")
    };
    assert_eq!(record.timestamp_ms, 1_791_011_190_666);
    assert_eq!(record.model.as_deref(), Some("grok-4.6"));
    assert_eq!(record.model_calls, Some(6));
    assert_eq!(record.reported_cost_usd, None);
    assert_eq!(
        record.tokens,
        UsageTokens {
            uncached_input: Some(1200),
            cache_read: Some(6000),
            cache_write: Some(0),
            cache_write_1h: None,
            output: Some(204),
            reasoning: Some(72),
        }
    );
}

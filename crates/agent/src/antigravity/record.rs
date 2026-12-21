use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use turso::Value;

use crate::process::JsonlTailer;
use crate::{AgentEvent, ContextFreshness, TokenUsage, TurnStatus};

const ERROR_STEP: i64 = 17;
const STEP_STATUS_PENDING: i64 = 1;
const STEP_STATUS_RUNNING: i64 = 2;
const STEP_STATUS_GENERATING: i64 = 8;
const STEP_STATUS_WAITING: i64 = 9;
const STEP_STATUS_QUEUED: i64 = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LastStep {
    pub(super) index: i64,
    pub(super) error: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct RecordState {
    pub(super) last: Option<LastStep>,
    pub(super) has_generating_step: bool,
    pub(super) running_steps: HashSet<i64>,
}

impl RecordState {
    pub(super) fn has_active_step(&self) -> bool {
        self.has_generating_step || !self.running_steps.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ProactiveEnd {
    pub(super) step_index: i64,
    pub(super) status: TurnStatus,
    pub(super) usage: Option<TokenUsage>,
}

#[derive(Deserialize)]
struct TranscriptStep {
    step_index: i64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    tool_calls: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    input_tokens: Option<u64>,
    #[serde(default)]
    cache_read_tokens: Option<u64>,
    #[serde(default)]
    output_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct ErrorStep {
    step_index: i64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    content: Option<String>,
}

pub(super) fn error_text(transcript: &Path, after_step: Option<i64>) -> Option<String> {
    let text = std::fs::read_to_string(transcript).ok()?;
    text.lines()
        .filter_map(|line| serde_json::from_str::<ErrorStep>(line).ok())
        .filter(|step| {
            step.kind == "ERROR_MESSAGE" && after_step.is_none_or(|seen| step.step_index > seen)
        })
        .max_by_key(|step| step.step_index)
        .and_then(|step| {
            [step.error, step.content]
                .into_iter()
                .flatten()
                .find(|text| !text.trim().is_empty())
        })
}

pub(super) fn path(state_dir: &Path, session_id: &str) -> PathBuf {
    state_dir
        .join("conversations")
        .join(format!("{session_id}.db"))
}

pub(super) fn transcript_path(state_dir: &Path, session_id: &str) -> PathBuf {
    state_dir
        .join("brain")
        .join(session_id)
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl")
}

pub(super) fn record_state(record: &Path) -> Option<RecordState> {
    match read_record_state(record) {
        Ok(state) => state,
        Err(err) => {
            log::debug!(
                "antigravity: the session record {} was not read: {err}",
                record.display()
            );
            None
        }
    }
}

pub(super) fn last_step(record: &Path) -> Option<LastStep> {
    record_state(record)?.last
}

pub(super) fn proactive_turn_end(
    record: &Path,
    transcript: &Path,
    after_step: Option<i64>,
    context: Option<TokenUsage>,
) -> Option<ProactiveEnd> {
    if let Some(state) = record_state(record) {
        if state.has_generating_step {
            return None;
        }
        if let Some(last) = state.last
            && last.error
            && after_step.is_none_or(|seen| last.index > seen)
        {
            return Some(ProactiveEnd {
                step_index: last.index,
                status: TurnStatus::Failed,
                usage: context,
            });
        }
    }

    let text = std::fs::read_to_string(transcript).ok()?;
    let mut latest: Option<TranscriptStep> = None;
    let mut input_tokens: u64 = 0;
    let mut cached_tokens: u64 = 0;
    let mut output_tokens: u64 = 0;
    let mut saw_usage = false;
    let mut saw_cached = false;

    for line in text.lines() {
        let Ok(step) = serde_json::from_str::<TranscriptStep>(line) else {
            continue;
        };
        if after_step.is_some_and(|seen| step.step_index <= seen) {
            continue;
        }
        if after_step.is_some() && step.kind == "PLANNER_RESPONSE" {
            if let Some(input) = step.input_tokens {
                input_tokens = input_tokens.saturating_add(input);
                saw_usage = true;
            }
            if let Some(cached) = step.cache_read_tokens {
                cached_tokens = cached_tokens.saturating_add(cached);
                saw_cached = true;
                saw_usage = true;
            }
            if let Some(output) = step.output_tokens {
                output_tokens = output_tokens.saturating_add(output);
                saw_usage = true;
            }
        }
        if latest
            .as_ref()
            .is_none_or(|current| step.step_index >= current.step_index)
        {
            latest = Some(step);
        }
    }

    let latest = latest?;
    let has_tool_calls = latest
        .tool_calls
        .as_ref()
        .is_some_and(|calls| !calls.is_empty());
    if latest.kind != "PLANNER_RESPONSE" || latest.status != "DONE" || has_tool_calls {
        return None;
    }

    let usage = if after_step.is_some() && saw_usage {
        let total = input_tokens
            .saturating_add(cached_tokens)
            .saturating_add(output_tokens);
        Some(TokenUsage {
            freshness: ContextFreshness::Current,
            turn_processed_tokens: Some(total),
            input_tokens: Some(input_tokens),
            cached_input_tokens: saw_cached.then_some(cached_tokens),
            output_tokens: Some(output_tokens),
            used_tokens: context.and_then(|c| c.used_tokens),
            context_window: context.and_then(|c| c.context_window),
            cost_usd: context.and_then(|c| c.cost_usd),
            ..TokenUsage::default()
        })
    } else {
        context
    };

    Some(ProactiveEnd {
        step_index: latest.step_index,
        status: TurnStatus::Completed,
        usage,
    })
}

fn read_record_state(record: &Path) -> Result<Option<RecordState>, String> {
    if !record.exists() {
        return Ok(None);
    }
    smol::future::block_on(async {
        let failed = |err: turso::Error| err.to_string();
        let database = turso::Builder::new_local(&record.to_string_lossy())
            .read_only(true)
            .build()
            .await
            .map_err(failed)?;
        let connection = database.connect().map_err(failed)?;
        let mut statement = connection
            .prepare("SELECT idx, step_type FROM steps ORDER BY idx DESC LIMIT 1")
            .await
            .map_err(failed)?;
        let mut rows = statement.query(()).await.map_err(failed)?;
        let last = match rows.next().await.map_err(failed)? {
            None => None,
            Some(row) => match (row.get_value(0), row.get_value(1)) {
                (Ok(Value::Integer(index)), Ok(Value::Integer(kind))) => Some(LastStep {
                    index,
                    error: kind == ERROR_STEP,
                }),
                other => return Err(format!("a step row read as {other:?}")),
            },
        };
        let mut has_generating_step = false;
        let mut running_steps = HashSet::new();
        let mut active = connection
            .prepare(&format!(
                "SELECT idx, status FROM steps WHERE status IN ({STEP_STATUS_PENDING}, {STEP_STATUS_RUNNING}, {STEP_STATUS_GENERATING}, {STEP_STATUS_WAITING}, {STEP_STATUS_QUEUED})"
            ))
            .await
            .map_err(failed)?;
        let mut active_rows = active.query(()).await.map_err(failed)?;
        while let Some(row) = active_rows.next().await.map_err(failed)? {
            match (row.get_value(0), row.get_value(1)) {
                (Ok(Value::Integer(_)), Ok(Value::Integer(STEP_STATUS_GENERATING))) => {
                    has_generating_step = true;
                }
                (Ok(Value::Integer(index)), Ok(Value::Integer(_))) => {
                    running_steps.insert(index);
                }
                other => return Err(format!("an active step row read as {other:?}")),
            }
        }
        Ok(Some(RecordState {
            last,
            has_generating_step,
            running_steps,
        }))
    })
}

pub(super) fn split_served_model(raw: &str) -> (&str, Option<&'static str>) {
    let trimmed = raw.trim();
    for effort in ["minimal", "low", "medium", "high", "xhigh", "max"] {
        if let Some(base) = trimmed
            .strip_suffix(effort)
            .and_then(|base| base.strip_suffix('-'))
            && !base.is_empty()
        {
            return (base, Some(effort));
        }
    }
    (trimmed, None)
}

pub(super) fn normalize_served_model(raw: &str) -> String {
    split_served_model(raw).0.to_owned()
}

#[derive(Deserialize)]
struct ModelStepLine {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    model: Option<String>,
}

pub(super) struct ParentModelTailer {
    tail: JsonlTailer,
    last_model: Option<String>,
}

impl ParentModelTailer {
    pub(super) fn open(path: PathBuf, initial_model: Option<String>) -> Self {
        let mut tailer = Self {
            tail: JsonlTailer::new(path),
            last_model: initial_model
                .as_deref()
                .map(normalize_served_model)
                .filter(|m| !m.is_empty()),
        };
        let _ = tailer.drain_models(false);
        tailer
    }

    pub(super) fn poll(&mut self) -> Vec<AgentEvent> {
        self.drain_models(true)
    }

    fn drain_models(&mut self, emit: bool) -> Vec<AgentEvent> {
        let mut events = Vec::new();
        let _ = self.tail.read_json::<ModelStepLine>(|step| {
            if step.kind != "PLANNER_RESPONSE" {
                return;
            }
            let Some(model) = step
                .model
                .as_deref()
                .map(normalize_served_model)
                .filter(|m| !m.is_empty())
            else {
                return;
            };
            if self.last_model.as_deref() == Some(model.as_str()) {
                return;
            }
            let from = self.last_model.replace(model.clone());
            if emit && from.is_some() {
                events.push(AgentEvent::ServedModel {
                    model,
                    from,
                    reason: None,
                });
            }
        });
        events
    }
}

#[cfg(test)]
pub(super) fn write_steps_db(path: &Path, rows: &[(i64, i64, i64)]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let _ = std::fs::remove_file(path);
    smol::future::block_on(async {
        let database = turso::Builder::new_local(&path.to_string_lossy())
            .build()
            .await
            .unwrap();
        let conn = database.connect().unwrap();
        conn.execute(
            "CREATE TABLE steps (idx integer, step_type integer NOT NULL DEFAULT 0, \
             status integer NOT NULL DEFAULT 3, PRIMARY KEY (idx))",
            (),
        )
        .await
        .unwrap();
        for &(idx, kind, status) in rows {
            conn.execute(
                "INSERT INTO steps (idx, step_type, status) VALUES (?, ?, ?)",
                (idx, kind, status),
            )
            .await
            .unwrap();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn temp_steps_db(kinds: &[i64]) -> (TempDir, PathBuf) {
        let dir = TempDir::new("agy-record-test");
        let path = dir.path().join("session.db");
        let rows: Vec<_> = kinds
            .iter()
            .enumerate()
            .map(|(i, &k)| (i as i64, k, 3_i64))
            .collect();
        write_steps_db(&path, &rows);
        (dir, path)
    }

    #[test]
    fn the_last_step_says_whether_the_turn_closed_on_an_error() {
        for (kinds, expected) in [
            (
                &[14, ERROR_STEP][..],
                Some(LastStep {
                    index: 1,
                    error: true,
                }),
            ),
            (
                &[14, ERROR_STEP, 14, 15][..],
                Some(LastStep {
                    index: 3,
                    error: false,
                }),
            ),
            (&[][..], None),
        ] {
            let (_dir, db) = temp_steps_db(kinds);
            assert_eq!(last_step(&db), expected);
            if kinds.is_empty() {
                assert_eq!(last_step(&db.with_file_name("missing.db")), None);
            }
        }
    }

    #[test]
    fn proactive_turn_ends_only_on_terminal_planner_step_or_error() {
        let (_dir, db) = temp_steps_db(&[14, 15, 101, 15]);
        let transcript = db.with_file_name("transcript.jsonl");
        let context = Some(TokenUsage {
            freshness: ContextFreshness::Current,
            used_tokens: Some(420),
            context_window: Some(1_048_576),
            ..TokenUsage::default()
        });

        let s1 = r#"{"step_index":1,"type":"PLANNER_RESPONSE","status":"DONE","input_tokens":50,"output_tokens":10}"#;
        let s3 = r#"{"step_index":3,"type":"PLANNER_RESPONSE","status":"DONE","input_tokens":100,"cache_read_tokens":20,"output_tokens":15,"tool_calls":[{"name":"read_file","args":{}}]}"#;
        let s4 = r#"{"step_index":4,"type":"GENERIC","status":"DONE","content":"ok"}"#;
        let s5 = r#"{"step_index":5,"type":"PLANNER_RESPONSE","status":"DONE","input_tokens":40,"cache_read_tokens":80,"output_tokens":25,"content":"Done"}"#;

        std::fs::write(&transcript, format!("{s1}\n{s3}\n")).unwrap();
        assert_eq!(proactive_turn_end(&db, &transcript, Some(1), context), None);

        let (_dir_done, db_done) = temp_steps_db(&[14, 15, 101, 15, 132, 15]);
        std::fs::write(&transcript, format!("{s1}\n{s3}\n{s4}\n{s5}\n")).unwrap();
        let end = proactive_turn_end(&db_done, &transcript, Some(1), context).unwrap();
        assert_eq!((end.step_index, end.status), (5, TurnStatus::Completed));
        let u = end.usage.unwrap();
        assert_eq!(
            (
                u.turn_processed_tokens,
                u.total_processed_tokens,
                u.input_tokens,
                u.cached_input_tokens,
                u.output_tokens
            ),
            (Some(280), None, Some(140), Some(100), Some(40))
        );
        assert_eq!(
            proactive_turn_end(&db_done, &transcript, None, context)
                .unwrap()
                .usage,
            context
        );

        let (_dir_err, db_err) = temp_steps_db(&[14, 15, 101, ERROR_STEP]);
        let end = proactive_turn_end(&db_err, &transcript, Some(1), context).unwrap();
        assert_eq!((end.step_index, end.status), (3, TurnStatus::Failed));

        let dir_gen = TempDir::new("agy-record-gen");
        let db_gen = dir_gen.path().join("session.db");
        write_steps_db(
            &db_gen,
            &[
                (1, 15, 3),
                (2, 132, STEP_STATUS_RUNNING),
                (3, ERROR_STEP, 3),
                (4, 15, STEP_STATUS_GENERATING),
                (5, 132, 6),
                (6, 132, 7),
            ],
        );
        let state = record_state(&db_gen).unwrap();
        assert!(state.has_generating_step && state.has_active_step());
        assert_eq!(state.running_steps, HashSet::from([2]));
        assert_eq!(
            proactive_turn_end(&db_gen, &transcript, Some(1), context),
            None
        );
    }

    #[test]
    fn parent_model_tailer_tracks_orchestrator_switches_and_ignores_thought_suffixes() {
        let dir = TempDir::new("agy-model-tail");
        let transcript = dir.path().join("transcript.jsonl");
        let mut plain = ParentModelTailer::open(transcript.clone(), Some("gemini-4-neon".into()));
        std::fs::write(
            &transcript,
            concat!(
                r#"{"step_index":1,"type":"PLANNER_RESPONSE","model":"gemini-4-neon-high"}"#,
                "\n",
                r#"{"step_index":2,"type":"PLANNER_RESPONSE","model":"gemini-4-neon-low"}"#,
                "\n",
                r#"{"step_index":3,"type":"PLANNER_RESPONSE","model":"gemini-4-neon-xhigh"}"#,
                "\n",
            ),
        )
        .unwrap();
        assert!(plain.poll().is_empty());

        let orch_transcript = dir.path().join("orch.jsonl");
        let write_line = |step: u64, model: &str| {
            use std::io::Write as _;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&orch_transcript)
                .unwrap();
            writeln!(
                f,
                r#"{{"step_index":{step},"type":"PLANNER_RESPONSE","model":"{model}"}}"#
            )
            .unwrap();
        };
        write_line(1, "gemini-pro-orchestrator-neon");
        let mut orch = ParentModelTailer::open(
            orch_transcript.clone(),
            Some("gemini-pro-orchestrator-neon".into()),
        );
        assert!(orch.poll().is_empty());

        write_line(64, "gemini-flash-worker-agy");
        assert_eq!(
            orch.poll(),
            vec![AgentEvent::ServedModel {
                model: "gemini-flash-worker-agy".into(),
                from: Some("gemini-pro-orchestrator-neon".into()),
                reason: None,
            }]
        );
        write_line(66, "gemini-flash-worker-agy");
        assert!(orch.poll().is_empty());

        write_line(121, "gemini-pro-orchestrator-neon");
        assert_eq!(
            orch.poll(),
            vec![AgentEvent::ServedModel {
                model: "gemini-pro-orchestrator-neon".into(),
                from: Some("gemini-flash-worker-agy".into()),
                reason: None,
            }]
        );
    }
}

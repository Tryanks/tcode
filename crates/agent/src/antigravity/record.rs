//! Antigravity's own record of a session: one SQLite database a conversation,
//! `conversations/<session id>.db` under its state directory, whose `steps`
//! table holds a row for each step of the trajectory, alongside its step log
//! `brain/<session id>/.system_generated/logs/transcript.jsonl` (agy 1.5.14).
//!
//! Over ACP the agent ends a turn whose upstream request failed as it ends any
//! other: the error is a chat message and the stop reason `end_turn`. Only
//! this record says the turn closed on an error step. Likewise, autonomous
//! replies after a prompt ends (from scheduled timers or subagents) arrive over
//! `session/update` with no `session/prompt` response; the step log and record
//! say when the final reply step completed and what tokens it used.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use turso::Value;

use crate::{AgentEvent, ContextFreshness, TokenUsage, TurnStatus};

/// The type of the step a turn ends on when its upstream request failed: the
/// last step of every such turn in the records agy 1.5.14 wrote for prompts
/// its API refused.
const ERROR_STEP: i64 = 17;

/// Step statuses observed in agy 1.5.25 `conversations/<id>.db`:
/// `3` = DONE, `6` = RUNNING (background task), `7` = ERROR,
/// `8` = GENERATING (in-flight planner response), `9` = CANCELED.
const STEP_STATUS_RUNNING: i64 = 6;
const STEP_STATUS_GENERATING: i64 = 8;

/// The last step a session's record holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LastStep {
    pub(super) index: i64,
    pub(super) error: bool,
}

/// Snapshot of a session's SQLite step table: its latest step plus any
/// still-active (`RUNNING` or `GENERATING`) steps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct RecordState {
    pub(super) last: Option<LastStep>,
    /// True while any step in the database is `GENERATING` (8).
    pub(super) has_generating_step: bool,
    /// Step indices currently marked `RUNNING` (6) in the database.
    pub(super) running_steps: HashSet<i64>,
}

impl RecordState {
    pub(super) fn has_active_step(&self) -> bool {
        self.has_generating_step || !self.running_steps.is_empty()
    }
}

/// The completion of an agent-initiated (proactive) turn, read from the
/// session's database and transcript log.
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

/// Where the record of session `session_id` is kept under the agent's state
/// directory `state_dir` ([`super::state_dirs`]).
pub(super) fn path(state_dir: &Path, session_id: &str) -> PathBuf {
    state_dir
        .join("conversations")
        .join(format!("{session_id}.db"))
}

/// Where the plain-JSONL step transcript of session `session_id` is kept under
/// `state_dir`.
pub(super) fn transcript_path(state_dir: &Path, session_id: &str) -> PathBuf {
    state_dir
        .join("brain")
        .join(session_id)
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl")
}

/// Read the latest step and any active (`RUNNING` / `GENERATING`) steps from
/// `record`; `None` when the file is absent or cannot be read.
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

/// The last step in the record at `record`; `None` where it holds none yet
/// or cannot be read. The agent has the file open while the session lives, as
/// SQLite shares it; it is opened read-only, which takes no lock on it and
/// reads the steps still in its write-ahead log.
pub(super) fn last_step(record: &Path) -> Option<LastStep> {
    record_state(record)?.last
}

/// Whether the autonomous (proactive) work that began after `after_step` has
/// reached a terminal step: either an `ERROR_STEP` in the session database or
/// a completed `PLANNER_RESPONSE` with no `tool_calls` in `transcript.jsonl`,
/// provided no step is currently `RUNNING` or `GENERATING` in the database.
/// When `after_step` is unknown (`None`), token summation across earlier steps
/// is skipped and only `context` is returned.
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
    // Turso's API is async and drives its own I/O.
    smol::future::block_on(async {
        let failed = |err: turso::Error| err.to_string();
        // Turso locks a file it may write for itself alone, and the agent
        // holds SQLite's shared lock on this one.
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
        // Older test fixtures omit the `status` column; degrade cleanly when absent.
        if let Ok(mut active_stmt) = connection
            .prepare(&format!(
                "SELECT idx, status FROM steps WHERE status IN ({STEP_STATUS_RUNNING}, {STEP_STATUS_GENERATING})"
            ))
            .await
            && let Ok(mut active_rows) = active_stmt.query(()).await
        {
            while let Ok(Some(row)) = active_rows.next().await {
                if let (Ok(Value::Integer(index)), Ok(Value::Integer(status))) =
                    (row.get_value(0), row.get_value(1))
                {
                    if status == STEP_STATUS_GENERATING {
                        has_generating_step = true;
                    } else if status == STEP_STATUS_RUNNING {
                        running_steps.insert(index);
                    }
                }
            }
        }
        Ok(Some(RecordState {
            last,
            has_generating_step,
            running_steps,
        }))
    })
}

/// Strip Antigravity's per-step thought-level suffix (`-minimal`, `-low`,
/// `-medium`, `-high`, `-max`) from a `transcript.jsonl` model id so
/// `gemini-4-neon-high` compares equal to the catalog id `gemini-4-neon` and
/// thought-level changes do not emit false model switches.
pub(super) fn normalize_served_model(raw: &str) -> String {
    let trimmed = raw.trim();
    for suffix in ["-minimal", "-low", "-medium", "-high", "-max"] {
        if let Some(base) = trimmed.strip_suffix(suffix)
            && !base.is_empty()
        {
            return base.to_owned();
        }
    }
    trimmed.to_owned()
}

#[derive(Deserialize)]
struct ModelStepLine {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    model: Option<String>,
}

/// Incremental reader for a session's `transcript.jsonl` that reports
/// [`AgentEvent::ServedModel`] whenever Antigravity switches the model serving
/// `PLANNER_RESPONSE` steps (e.g. Orchestrator handing off between its
/// planning model and execution model, where `agy acp` emits no wire model
/// change update).
pub(super) struct ParentModelTailer {
    path: PathBuf,
    offset: u64,
    last_model: Option<String>,
}

impl ParentModelTailer {
    /// Seed from any existing transcript lines (without emitting historical
    /// changes), falling back to `initial_model` for a fresh session.
    pub(super) fn open(path: PathBuf, initial_model: Option<String>) -> Self {
        let mut tailer = Self {
            path,
            offset: 0,
            last_model: initial_model
                .as_deref()
                .map(normalize_served_model)
                .filter(|m| !m.is_empty()),
        };
        let _ = tailer.drain_models(false);
        tailer
    }

    /// Read any newly appended complete lines from `transcript.jsonl` and emit
    /// [`AgentEvent::ServedModel`] for each observed model transition.
    pub(super) fn poll(&mut self) -> Vec<AgentEvent> {
        self.drain_models(true)
    }

    fn drain_models(&mut self, emit: bool) -> Vec<AgentEvent> {
        let Ok(meta) = std::fs::metadata(&self.path) else {
            return Vec::new();
        };
        if meta.len() <= self.offset {
            return Vec::new();
        }
        let Ok(mut file) = File::open(&self.path) else {
            return Vec::new();
        };
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut reader = BufReader::new(file);
        let mut events = Vec::new();
        loop {
            let mut line = String::new();
            let Ok(read) = reader.read_line(&mut line) else {
                break;
            };
            if read == 0 || !line.ends_with('\n') {
                break;
            }
            self.offset += read as u64;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(step) = serde_json::from_str::<ModelStepLine>(trimmed) else {
                continue;
            };
            if step.kind != "PLANNER_RESPONSE" {
                continue;
            }
            let Some(model) = step
                .model
                .as_deref()
                .map(normalize_served_model)
                .filter(|m| !m.is_empty())
            else {
                continue;
            };
            if self.last_model.as_deref() == Some(model.as_str()) {
                continue;
            }
            let from = self.last_model.replace(model.clone());
            if emit && from.is_some() {
                events.push(AgentEvent::ServedModel {
                    model,
                    from,
                    reason: None,
                });
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record with the `steps` table of agy 1.5.14's conversation
    /// databases (`idx` and `step_type` of its eleven columns), holding one
    /// step of each of `kinds` in order. The step types are invented but for
    /// the error step's.
    fn record(kinds: &[i64]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tcode-agy-record-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.db");
        smol::future::block_on(async {
            let database = turso::Builder::new_local(&path.to_string_lossy())
                .build()
                .await
                .unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute(
                    "CREATE TABLE steps (idx integer, step_type integer NOT NULL DEFAULT 0, \
                     PRIMARY KEY (idx))",
                    (),
                )
                .await
                .unwrap();
            for (index, kind) in kinds.iter().enumerate() {
                connection
                    .execute(
                        "INSERT INTO steps (idx, step_type) VALUES (?, ?)",
                        (index as i64, *kind),
                    )
                    .await
                    .unwrap();
            }
        });
        path
    }

    /// The record's last step is what a turn closed on: an error step where
    /// its upstream request failed, and any other where the model answered.
    /// A record with no step, or none at all, says nothing.
    #[test]
    fn the_last_step_says_whether_the_turn_closed_on_an_error() {
        let failed = record(&[14, ERROR_STEP]);
        assert_eq!(
            last_step(&failed),
            Some(LastStep {
                index: 1,
                error: true
            })
        );
        let answered = record(&[14, ERROR_STEP, 14, 15]);
        assert_eq!(
            last_step(&answered),
            Some(LastStep {
                index: 3,
                error: false
            })
        );
        let empty = record(&[]);
        assert_eq!(last_step(&empty), None);
        assert_eq!(last_step(&empty.with_file_name("missing.db")), None);
        for path in [failed, answered, empty] {
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }

    /// Synthetic fixture shaped from `agy` 1.5.14 (`conversations/<sid>.db`
    /// and `brain/<sid>/.system_generated/logs/transcript.jsonl`): a `PLANNER_RESPONSE`
    /// with `tool_calls` does not end a proactive turn, a terminal response sums
    /// only steps after `after_step` when known, and `ERROR_STEP` fails it.
    #[test]
    fn proactive_turn_ends_only_on_terminal_planner_step_or_error() {
        let db = record(&[14, 15, 101, 15]);
        let transcript = db.with_file_name("transcript.jsonl");
        let context = Some(TokenUsage {
            freshness: ContextFreshness::Current,
            used_tokens: Some(420),
            context_window: Some(1_048_576),
            ..TokenUsage::default()
        });

        // A planner step carrying tool calls is mid-turn, not finished.
        std::fs::write(
            &transcript,
            concat!(
                r#"{"step_index":1,"type":"PLANNER_RESPONSE","status":"DONE","input_tokens":50,"output_tokens":10}"#,
                "\n",
                r#"{"step_index":3,"type":"PLANNER_RESPONSE","status":"DONE","input_tokens":100,"cache_read_tokens":20,"output_tokens":15,"tool_calls":[{"name":"read_file","args":{}}]}"#,
                "\n",
            ),
        )
        .unwrap();
        assert_eq!(proactive_turn_end(&db, &transcript, Some(1), context), None);

        // After the tool step completes and a final planner step answers
        // without tool calls, proactive_turn_end sums all steps after `seen`.
        let db_done = record(&[14, 15, 101, 15, 132, 15]);
        std::fs::write(
            &transcript,
            concat!(
                r#"{"step_index":1,"type":"PLANNER_RESPONSE","status":"DONE","input_tokens":50,"output_tokens":10}"#,
                "\n",
                r#"{"step_index":3,"type":"PLANNER_RESPONSE","status":"DONE","input_tokens":100,"cache_read_tokens":20,"output_tokens":15,"tool_calls":[{"name":"read_file","args":{}}]}"#,
                "\n",
                r#"{"step_index":4,"type":"GENERIC","status":"DONE","content":"ok"}"#,
                "\n",
                r#"{"step_index":5,"type":"PLANNER_RESPONSE","status":"DONE","input_tokens":40,"cache_read_tokens":80,"output_tokens":25,"content":"Done"}"#,
                "\n",
            ),
        )
        .unwrap();
        let end = proactive_turn_end(&db_done, &transcript, Some(1), context).unwrap();
        assert_eq!(end.step_index, 5);
        assert_eq!(end.status, TurnStatus::Completed);
        let usage = end.usage.unwrap();
        assert_eq!(usage.turn_processed_tokens, Some(280));
        assert_eq!(usage.total_processed_tokens, None);
        assert_eq!(usage.input_tokens, Some(140));
        assert_eq!(usage.cached_input_tokens, Some(100));
        assert_eq!(usage.output_tokens, Some(40));

        // Unknown `after_step` avoids double-counting earlier turns.
        let end_unknown = proactive_turn_end(&db_done, &transcript, None, context).unwrap();
        assert_eq!(end_unknown.usage, context);

        // An error step closes the proactive turn as Failed even without a
        // transcript line for it.
        let db_err = record(&[14, 15, 101, ERROR_STEP]);
        let end = proactive_turn_end(&db_err, &transcript, Some(1), context).unwrap();
        assert_eq!(end.step_index, 3);
        assert_eq!(end.status, TurnStatus::Failed);

        // While SQLite reports an in-flight `GENERATING` step (status 8), the
        // proactive turn is still running even if earlier steps ended.
        let dir_gen =
            std::env::temp_dir().join(format!("tcode-agy-record-gen-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir_gen).unwrap();
        let db_gen = dir_gen.join("session.db");
        smol::future::block_on(async {
            let database = turso::Builder::new_local(&db_gen.to_string_lossy())
                .build()
                .await
                .unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute(
                    "CREATE TABLE steps (idx integer, step_type integer NOT NULL DEFAULT 0, status integer NOT NULL DEFAULT 3, PRIMARY KEY (idx))",
                    (),
                )
                .await
                .unwrap();
            for (idx, kind, status) in [
                (1_i64, 15_i64, 3_i64),
                (2, 132, STEP_STATUS_RUNNING),
                (3, ERROR_STEP, 3),
                (4, 15, STEP_STATUS_GENERATING),
            ] {
                connection
                    .execute(
                        "INSERT INTO steps (idx, step_type, status) VALUES (?, ?, ?)",
                        (idx, kind, status),
                    )
                    .await
                    .unwrap();
            }
        });
        let state = record_state(&db_gen).unwrap();
        assert!(state.has_generating_step);
        assert!(state.running_steps.contains(&2));
        assert!(state.has_active_step());
        assert_eq!(
            proactive_turn_end(&db_gen, &transcript, Some(1), context),
            None
        );

        for path in [db, db_done, db_err, db_gen] {
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }

    /// Orchestrator turns switch models in `transcript.jsonl`
    /// (`gemini-pro-orchestrator-neon` <-> `gemini-flash-worker-agy`) without
    /// emitting ACP config updates; `ParentModelTailer` emits `ServedModel` on
    /// real switches while ignoring thought-level suffixes and historical lines.
    #[test]
    fn parent_model_tailer_tracks_orchestrator_switches_and_ignores_thought_suffixes() {
        let dir =
            std::env::temp_dir().join(format!("tcode-agy-model-tail-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join("transcript.jsonl");

        // Fresh non-orchestrator session: `-high` suffix matches requested base model.
        let mut plain =
            ParentModelTailer::open(transcript.clone(), Some("gemini-4-neon".to_owned()));
        std::fs::write(
            &transcript,
            concat!(
                r#"{"step_index":1,"type":"PLANNER_RESPONSE","model":"gemini-4-neon-high"}"#,
                "\n",
                r#"{"step_index":2,"type":"PLANNER_RESPONSE","model":"gemini-4-neon-low"}"#,
                "\n",
            ),
        )
        .unwrap();
        assert!(plain.poll().is_empty());

        // Orchestrator session seeded from existing transcript does not replay
        // old lines, then reports planner <-> worker switches as they append.
        let orch_transcript = dir.join("orch.jsonl");
        std::fs::write(
            &orch_transcript,
            concat!(
                r#"{"step_index":1,"type":"PLANNER_RESPONSE","model":"gemini-pro-orchestrator-neon"}"#,
                "\n",
            ),
        )
        .unwrap();
        let mut orch = ParentModelTailer::open(
            orch_transcript.clone(),
            Some("gemini-pro-orchestrator-neon".to_owned()),
        );
        assert!(orch.poll().is_empty());

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&orch_transcript)
            .unwrap();
        use std::io::Write as _;
        writeln!(
            file,
            r#"{{"step_index":64,"type":"PLANNER_RESPONSE","model":"gemini-flash-worker-agy"}}"#
        )
        .unwrap();
        assert_eq!(
            orch.poll(),
            vec![AgentEvent::ServedModel {
                model: "gemini-flash-worker-agy".to_owned(),
                from: Some("gemini-pro-orchestrator-neon".to_owned()),
                reason: None,
            }]
        );
        // Repeating the same worker model emits nothing.
        writeln!(
            file,
            r#"{{"step_index":66,"type":"PLANNER_RESPONSE","model":"gemini-flash-worker-agy"}}"#
        )
        .unwrap();
        assert!(orch.poll().is_empty());

        // Switching back to the planning model emits the return transition.
        writeln!(
            file,
            r#"{{"step_index":121,"type":"PLANNER_RESPONSE","model":"gemini-pro-orchestrator-neon"}}"#
        )
        .unwrap();
        assert_eq!(
            orch.poll(),
            vec![AgentEvent::ServedModel {
                model: "gemini-pro-orchestrator-neon".to_owned(),
                from: Some("gemini-flash-worker-agy".to_owned()),
                reason: None,
            }]
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

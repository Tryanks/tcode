use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use smol::channel::Sender;

use super::record;
use super::subagents::ProactiveTracker;
use crate::acp_session::{State, TurnEnd};
use crate::{AgentEvent, Clock, MutexExt as _, SessionProcesses, TokenUsage, TurnStatus};

pub(super) const SILENCE: Duration = Duration::from_secs(15 * 60);

const CHECK: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Watchdog {
    heard: Mutex<Option<Instant>>,
}

impl Watchdog {
    pub(super) fn hear(&self, now: Instant) {
        *self.heard.lock_recover() = Some(now);
    }

    fn quiet_for(&self, state: &State, subagents: bool, now: Instant) -> Duration {
        let mut heard = self.heard.lock_recover();
        if state.turn().is_none() {
            *heard = None;
            return Duration::ZERO;
        }
        if state.awaiting_user() || state.tool_running() || subagents {
            *heard = Some(now);
            return Duration::ZERO;
        }
        now.saturating_duration_since(*heard.get_or_insert(now))
    }
}

pub(super) struct Record {
    pub(super) state_dir: PathBuf,
    pub(super) session_id: String,
    pub(super) steps: PathBuf,
    pub(super) transcript: PathBuf,
}

enum Reading {
    AtWork,
    Answered(Box<record::ProactiveEnd>, Option<String>),
    Nothing,
}

fn read(record: &Record, prompted: bool, seen: Option<i64>, usage: Option<TokenUsage>) -> Reading {
    if super::subagents::descendant_at_work(&record.state_dir, &record.session_id) {
        return Reading::AtWork;
    }
    match prompted.then(|| answered(record, seen, usage)).flatten() {
        Some(end) => {
            let said = (end.status == TurnStatus::Failed)
                .then(|| record::error_text(&record.transcript, seen))
                .flatten();
            Reading::Answered(Box::new(end), said)
        }
        None => Reading::Nothing,
    }
}

fn answered(
    record: &Record,
    seen: Option<i64>,
    usage: Option<TokenUsage>,
) -> Option<record::ProactiveEnd> {
    seen?;
    record::record_state(&record.steps).filter(|state| !state.has_active_step())?;
    record::proactive_turn_end(&record.steps, &record.transcript, seen, usage)
}

pub(super) async fn run(
    watchdog: Arc<Watchdog>,
    state: Arc<Mutex<State>>,
    proactive: Arc<Mutex<ProactiveTracker>>,
    events: Sender<AgentEvent>,
    processes: SessionProcesses,
    clock: Clock,
    record: Option<Record>,
) {
    let record = record.map(Arc::new);
    let quiet = |state: &State| {
        let tracker = proactive.lock_recover();
        let subagents = tracker.subagents_running;
        let prompted = tracker.active.is_none();
        (
            watchdog.quiet_for(state, subagents, clock.now()),
            prompted,
            tracker.seen,
        )
    };
    loop {
        clock.timer_at(clock.now() + CHECK).await;
        let (turn, (quiet_for, prompted, seen), usage) = {
            let state = state.lock_recover();
            let Some(turn) = state.turn().map(str::to_owned) else {
                let _ = quiet(&state);
                continue;
            };
            (turn, quiet(&state), state.usage())
        };
        let reading = match &record {
            Some(record) if quiet_for >= CHECK => {
                let record = record.clone();
                crate::process::unblock(move || read(&record, prompted, seen, usage)).await
            }
            _ => Reading::Nothing,
        };
        let answered = match reading {
            Reading::AtWork => {
                watchdog.hear(clock.now());
                continue;
            }
            Reading::Answered(end, said) => Some((*end, said)),
            Reading::Nothing => None,
        };
        let ended = {
            let mut state = state.lock_recover();
            if state.turn() != Some(turn.as_str()) {
                continue;
            }
            let (quiet_for, _, seen_now) = quiet(&state);
            match answered {
                Some((end, said)) if quiet_for >= CHECK && seen_now == seen => {
                    proactive.lock_recover().seen = Some(end.step_index);
                    let mut ended = vec![AgentEvent::Warning {
                        message: "Antigravity's own record shows this turn finished, but it never answered the request that started it, so Tcode closed the turn from that record and ended Antigravity; the next message starts it again.".to_owned(),
                    }];
                    ended.extend(state.end_turn(
                        &turn,
                        TurnEnd {
                            status: end.status,
                            message: said,
                            usage: end.usage,
                        },
                    ));
                    Some(ended)
                }
                _ if quiet_for >= SILENCE => {
                    let usage = state.usage();
                    Some(state.end_turn(
                        &turn,
                        TurnEnd {
                            status: TurnStatus::Failed,
                            message: Some(format!(
                                "Antigravity sent nothing for {} minutes with no tool, question or subagent open, so the turn was stopped and Antigravity was ended; the next message starts it again.",
                                SILENCE.as_secs() / 60
                            )),
                            usage,
                        },
                    ))
                }
                _ => None,
            }
        };
        let Some(ended) = ended else {
            continue;
        };
        for event in ended {
            if events.try_send(event).is_err() {
                return;
            }
        }
        processes.stop();
        return;
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use agent_client_protocol::v1::schema as acp;
    use serde_json::json;

    use super::*;
    use crate::ProviderKind;

    fn silent(watchdog: &Watchdog, state: &State, subagents: bool, now: Instant) -> bool {
        watchdog.quiet_for(state, subagents, now) >= SILENCE
    }

    fn tool(state: &mut State, status: &str) {
        let update: acp::SessionUpdate = serde_json::from_value(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "call-1",
            "title": "Run command",
            "kind": "execute",
            "status": status
        }))
        .unwrap();
        let _ = state.apply_update(update);
    }

    #[test]
    fn an_open_turn_fails_after_fifteen_silent_minutes_with_nothing_running() {
        let start = Instant::now();
        let at = |minutes: u64| start + Duration::from_secs(minutes * 60);
        let watchdog = Watchdog::default();
        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));

        assert!(!silent(&watchdog, &state, false, at(60)));

        let _ = state.begin_agent_turn("turn-1");
        watchdog.hear(at(0));
        assert!(!silent(&watchdog, &state, false, at(14)));
        watchdog.hear(at(10));
        assert!(!silent(&watchdog, &state, false, at(24)));
        assert!(silent(&watchdog, &state, false, at(25)));

        tool(&mut state, "in_progress");
        assert!(!silent(&watchdog, &state, false, at(60)));
        tool(&mut state, "completed");
        assert!(!silent(&watchdog, &state, false, at(74)));
        assert!(silent(&watchdog, &state, false, at(75)));

        assert!(!silent(&watchdog, &state, true, at(200)));
        assert!(!silent(&watchdog, &state, false, at(214)));
        assert!(silent(&watchdog, &state, false, at(215)));
    }

    /// Shape: the `steps` table and `transcript.jsonl` lines this module's siblings read
    /// (step type 14 user input, 15 planner response; status 3 done, 6 running).
    #[test]
    fn a_turn_is_answered_once_its_record_ends_on_a_finished_reply_with_nothing_running() {
        let dir = crate::test_support::TempDir::new("agy-watchdog");
        let record = Record {
            state_dir: dir.path().to_path_buf(),
            session_id: "session-1".to_owned(),
            steps: dir.path().join("session.db"),
            transcript: dir.path().join("transcript.jsonl"),
        };
        let asked =
            r#"{"step_index":1,"type":"USER_INPUT","status":"DONE","content":"Rename the flag"}"#;
        let working = r#"{"step_index":2,"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"run_command","args":{}}]}"#;
        let replied =
            r#"{"step_index":4,"type":"PLANNER_RESPONSE","status":"DONE","content":"Renamed."}"#;
        let write = |lines: &[&str]| std::fs::write(&record.transcript, lines.join("\n")).unwrap();

        record::write_steps_db(&record.steps, &[(0, 15, 3), (1, 14, 3), (2, 15, 3)]);
        write(&[asked, working]);
        assert_eq!(answered(&record, Some(0), None), None);

        record::write_steps_db(
            &record.steps,
            &[(0, 15, 3), (1, 14, 3), (2, 15, 3), (3, 21, 2), (4, 15, 3)],
        );
        write(&[asked, working, replied]);
        assert_eq!(answered(&record, Some(0), None), None);

        record::write_steps_db(
            &record.steps,
            &[(0, 15, 3), (1, 14, 3), (2, 15, 3), (3, 21, 3), (4, 15, 3)],
        );
        let end = answered(&record, Some(0), None).expect("the reply closed the turn");
        assert_eq!((end.step_index, end.status), (4, TurnStatus::Completed));
        assert_eq!(answered(&record, None, None), None);
        assert_eq!(answered(&record, Some(4), None), None);
    }
}

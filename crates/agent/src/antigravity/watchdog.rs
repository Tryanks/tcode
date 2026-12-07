use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use smol::channel::Sender;

use super::subagents::ProactiveTracker;
use crate::acp_session::{State, TurnEnd};
use crate::{AgentEvent, Clock, SessionProcesses, TurnStatus};

pub(super) const SILENCE: Duration = Duration::from_secs(15 * 60);

const CHECK: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Watchdog {
    heard: Mutex<Option<Instant>>,
}

impl Watchdog {
    pub(super) fn hear(&self, now: Instant) {
        *self.heard.lock().unwrap_or_else(|held| held.into_inner()) = Some(now);
    }

    pub(super) fn silent(&self, state: &State, subagents: bool, now: Instant) -> bool {
        let mut heard = self.heard.lock().unwrap_or_else(|held| held.into_inner());
        if state.turn().is_none() {
            *heard = None;
            return false;
        }
        if state.awaiting_user() || state.tool_running() || subagents {
            *heard = Some(now);
            return false;
        }
        match *heard {
            Some(at) => now.saturating_duration_since(at) >= SILENCE,
            None => {
                *heard = Some(now);
                false
            }
        }
    }
}

pub(super) async fn run(
    watchdog: Arc<Watchdog>,
    state: Arc<Mutex<State>>,
    proactive: Arc<Mutex<ProactiveTracker>>,
    events: Sender<AgentEvent>,
    processes: SessionProcesses,
    clock: Clock,
) {
    loop {
        clock.timer_at(clock.now() + CHECK).await;
        let ended = {
            let mut state = state.lock().unwrap_or_else(|held| held.into_inner());
            let subagents = proactive
                .lock()
                .unwrap_or_else(|held| held.into_inner())
                .subagents_running;
            match state.turn().map(str::to_owned) {
                Some(turn) if watchdog.silent(&state, subagents, clock.now()) => {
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

        assert!(!watchdog.silent(&state, false, at(60)));

        let _ = state.begin_agent_turn("turn-1");
        watchdog.hear(at(0));
        assert!(!watchdog.silent(&state, false, at(14)));
        watchdog.hear(at(10));
        assert!(!watchdog.silent(&state, false, at(24)));
        assert!(watchdog.silent(&state, false, at(25)));

        tool(&mut state, "in_progress");
        assert!(!watchdog.silent(&state, false, at(60)));
        tool(&mut state, "completed");
        assert!(!watchdog.silent(&state, false, at(74)));
        assert!(watchdog.silent(&state, false, at(75)));

        assert!(!watchdog.silent(&state, true, at(200)));
        assert!(!watchdog.silent(&state, false, at(214)));
        assert!(watchdog.silent(&state, false, at(215)));
    }
}

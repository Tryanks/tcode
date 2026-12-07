use agent::test_support::ev;
use agent::{
    AgentEvent, ProviderKind, RewindFailure, RewindFailureReason, RewindMode, SessionCommand,
    TurnStatus,
};
use serde_json::json;
use tcode_core::project::SessionMeta;
use tcode_core::session::EntryContent;
use tcode_protocol::{
    ClientPayload, Command, EventEnvelope, HostMessage, ServerEvent, Subscription, Topic,
};

use super::*;
use crate::app::test_support::*;
use crate::app::{Runtime, scripted_provider};

const THREAD: &str = "rewound-thread";

fn setup(
    name: &str,
    provider: ProviderKind,
    cx: &mut TestAppContext,
) -> (
    TestStore,
    TestEntity,
    smol::channel::Receiver<SessionCommand>,
) {
    let store = TestStore::new(name);
    let cwd = store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let (tx, rx) = smol::channel::unbounded();
    state.update(cx, |s, cx| {
        install(s, provider, cwd, Some(tx));
        checkpoint_two_turns(s, cx);
    });
    (store, state, rx)
}

fn install(
    state: &mut AppState,
    provider: ProviderKind,
    cwd: PathBuf,
    commands: Option<smol::channel::Sender<SessionCommand>>,
) {
    let mut session = ActiveSession::new(SessionMeta::new(provider, cwd, None), false, Vec::new());
    session.meta.id = THREAD.into();
    session.meta.resume_cursor = Some(agent::ResumeCursor(json!({ "session_id": "native" })));
    if let Some(cmds) = commands {
        let exec = state
            .executions
            .prepare(&state.settings, &session.meta)
            .unwrap();
        session.runtime = Runtime::Live(exec.connect(cmds));
    }
    state.sessions.push(session.meta.clone());
    state
        .residents
        .live
        .insert(session.meta.id.clone(), session);
}

fn checkpoint_two_turns(state: &mut AppState, cx: &mut HostCx) {
    for i in 1..=2 {
        let tid = format!("turn-{i}");
        for ev in [
            ev::turn_started(&tid),
            AgentEvent::TurnCheckpoint {
                turn_id: tid.clone(),
                checkpoint_id: format!("checkpoint-{i}"),
            },
            ev::turn_done(&tid),
        ] {
            state.record_event(THREAD, &ev, cx);
        }
        if let Some(s) = state.resident_mut(THREAD) {
            s.turn_in_flight = false;
        }
    }
}

fn rewind_cmd(client_id: &str) -> Command {
    let v = json!({
        "type": "rewind_turn",
        "content": { "session_id": THREAD, "turn": 1, "mode": "conversation", "client_id": client_id }
    });
    serde_json::from_value(v).unwrap()
}

fn completed(prefill: Option<&str>) -> AgentEvent {
    AgentEvent::RewindCompleted {
        checkpoint_id: "checkpoint-2".into(),
        mode: RewindMode::Conversation,
        prefill: prefill.map(str::to_owned),
        prefill_attachments: Vec::new(),
        later_history: agent::LaterHistory::Truncated,
        files: None,
        incomplete: None,
        undo_token: None,
    }
}

fn divider_count(state: &AppState) -> usize {
    state.residents.live[THREAD]
        .timeline
        .entries
        .iter()
        .filter(|e| matches!(e.content, EntryContent::Rewound(_)))
        .count()
}

fn drain_prefills(cx: &mut TestAppContext) -> Vec<(String, String)> {
    cx.drain_outgoing()
        .into_iter()
        .filter_map(|m| match m {
            HostMessage::Event(EventEnvelope {
                event:
                    ServerEvent::RewindPrefill {
                        client_id, text, ..
                    },
                ..
            }) => Some((client_id, text)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_cold_rewind_answers_the_client_that_asked_and_lets_the_provider_go() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-cold-rewind");
    let cwd = store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let scripted = scripted_provider(ProviderKind::ClaudeCode);
    let (commands, events) = (scripted.commands.clone(), scripted.events.clone());
    let state = cx.new_entity({
        let mut s = TestClientState::new((*store).clone());
        s.set_provider_launcher(scripted.launcher);
        s
    });
    state.update(cx, |s, cx| {
        install(s, ProviderKind::ClaudeCode, cwd, None);
        checkpoint_two_turns(s, cx);
    });
    state.deliver(
        cx,
        1,
        ClientPayload::Subscribe(Subscription::new(Topic::SessionStatus {
            session_id: THREAD.into(),
        })),
    );
    state.dispatch_command(cx, 2, rewind_cmd("phone"));
    assert!(matches!(
        cx.run_until_command(&commands),
        SessionCommand::Rewind { checkpoint_id, mode: RewindMode::Conversation } if checkpoint_id == "checkpoint-2"
    ));
    let pending = state
        .read(|s| s.session_status_snapshot(THREAD).unwrap())
        .rewind
        .unwrap()
        .pending;
    assert!(pending.is_some());

    events
        .try_send(completed(Some("the second prompt")))
        .unwrap();
    cx.run_until(|s| divider_count(s) == 1);
    assert_eq!(
        drain_prefills(cx),
        [("phone".into(), "the second prompt".into())]
    );

    cx.run_until_parked();
    cx.clock.advance(RESIDENT_IDLE_GRACE);
    cx.run_until(|s| matches!(s.residents.live[THREAD].runtime, Runtime::Idle));
    assert!(matches!(
        next_command(&commands),
        Ok(SessionCommand::Shutdown)
    ));
}

#[test]
fn a_send_waits_for_the_rewind_and_a_stale_target_or_refusal_changes_nothing() {
    let cx = &mut TestAppContext::default();
    let (_store, state, commands) = setup("tcode-rewind-sends", ProviderKind::ClaudeCode, cx);
    let status = |s: &TestEntity| s.read(|s| s.session_status_snapshot(THREAD).unwrap());

    state.dispatch_command(cx, 1, rewind_cmd("desktop"));
    cx.run_until_parked();
    assert!(matches!(
        next_command(&commands),
        Ok(SessionCommand::Rewind { .. })
    ));
    state.update(cx, |s, cx| {
        s.on_event(
            THREAD,
            AgentEvent::RewindFailed {
                checkpoint_id: "checkpoint-2".into(),
                mode: RewindMode::Conversation,
                failure: RewindFailure::new(
                    RewindFailureReason::ConversationChanged,
                    "stale_target".to_owned(),
                ),
            },
            cx,
        );
    });
    cx.run_until_parked();
    assert!(state.read(|s| {
        s.residents.live[THREAD].timeline.entries.iter().any(|e| {
            matches!(&e.content, EntryContent::RewindFailed { failure, .. } if failure.reason == RewindFailureReason::ConversationChanged)
        })
    }));
    assert!(status(&state).rewind.unwrap().pending.is_none());

    state.dispatch_command(cx, 2, rewind_cmd("desktop"));
    cx.run_until_parked();
    assert!(matches!(
        next_command(&commands),
        Ok(SessionCommand::Rewind { .. })
    ));
    state.dispatch_command(
        cx,
        3,
        Command::SendTurn {
            session_id: THREAD.into(),
            text: "sent while it rewinds".into(),
            attachment_paths: Vec::new(),
        },
    );
    cx.run_until_parked();
    assert!(next_command(&commands).is_err(), "the send waits");
    state.update(cx, |s, cx| {
        s.on_event(THREAD, completed(Some("the second prompt")), cx)
    });
    cx.run_until_parked();
    assert!(
        matches!(next_command(&commands), Ok(SessionCommand::SendTurn { text, .. }) if text.contains("sent while it rewinds"))
    );
    assert!(!status(&state).queue_held);

    state.update(cx, |s, cx| {
        s.record_event(
            THREAD,
            &AgentEvent::TurnCheckpoint {
                turn_id: "turn-3".into(),
                checkpoint_id: "checkpoint-3".into(),
            },
            cx,
        );
    });
    let stale: Command = serde_json::from_value(json!({
        "type": "rewind_turn",
        "content": { "session_id": THREAD, "turn": 1, "checkpoint_id": "checkpoint-2", "mode": "conversation" }
    }))
    .unwrap();
    assert_eq!(state.cmd_err_code(cx, stale), "rewind_unavailable");
    assert!(next_command(&commands).is_err());
}

#[test]
fn a_fork_offers_none_of_its_parents_restore_points() {
    let cx = &mut TestAppContext::default();
    let (_store, state, _commands) = setup("tcode-rewind-fork", ProviderKind::ClaudeCode, cx);
    state.update(cx, |s, cx| {
        let meta = s.sessions[0].clone();
        s.persist_meta(&meta, cx);
    });
    state.dispatch_command(
        cx,
        1,
        Command::ForkThread {
            id: THREAD.into(),
            at: None,
        },
    );
    fn fork(s: &TestClientState) -> Option<&tcode_core::session::Timeline> {
        s.residents
            .live
            .iter()
            .find(|(id, _)| *id != THREAD)
            .map(|(_, f)| &f.timeline)
    }
    cx.run_until(|s| fork(s).is_some_and(|f| !f.turns.is_empty()));
    cx.run_until_parked();
    state.read(|s| {
        assert!(
            fork(s)
                .unwrap()
                .turns
                .iter()
                .all(|t| t.provider_checkpoint_id.is_none())
        )
    });
}

#[test]
fn a_control_rewind_answers_with_the_harness_outcome() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-rewind");
    let cwd = store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let (tx, commands) = smol::channel::unbounded();
    let (reply, answer) = smol::channel::bounded(1);
    state.update(cx, |s, cx| {
        install(s, ProviderKind::ClaudeCode, cwd.clone(), Some(tx));
        s.sessions[0].project_id = Some("project".into());
        checkpoint_two_turns(s, cx);
        let mut caller = SessionMeta::new(ProviderKind::ClaudeCode, cwd, None);
        caller.id = "caller".into();
        caller.project_id = Some("project".into());
        s.sessions.push(caller);
        let op = control_mcp::ControlOp::Rewind(control_mcp::RewindParams {
            thread_id: THREAD.into(),
            turn: 1,
            mode: control_mcp::RewindScope::Conversation,
        });
        s.handle_control_call("caller".into(), op, None, reply, cx);
    });
    cx.run_until_parked();
    assert!(answer.is_empty(), "no answer before the harness's");
    assert!(matches!(
        next_command(&commands),
        Ok(SessionCommand::Rewind { .. })
    ));
    state.update(cx, |s, cx| {
        s.on_event(
            THREAD,
            AgentEvent::RewindFailed {
                checkpoint_id: "checkpoint-2".into(),
                mode: RewindMode::Conversation,
                failure: RewindFailure::new(RewindFailureReason::TurnRunning, None),
            },
            cx,
        );
    });
    let outcome = cx.run_until_recv(&answer).unwrap();
    assert_eq!(
        (&outcome["status"], &outcome["reason"]),
        (&json!("failed"), &json!("turn_running"))
    );
}

#[test]
fn a_rewind_during_a_running_turn_keeps_the_queued_message_waiting() {
    let cx = &mut TestAppContext::default();
    let (_store, state, commands) =
        setup("tcode-rewind-running-turn", ProviderKind::ClaudeCode, cx);
    state.update(cx, |s, cx| {
        s.on_event(THREAD, ev::turn_started("turn-3"), cx)
    });
    state.dispatch_command(
        cx,
        1,
        Command::SendTurn {
            session_id: THREAD.into(),
            text: "queued behind the turn".into(),
            attachment_paths: Vec::new(),
        },
    );
    state.dispatch_command(cx, 2, rewind_cmd("desktop"));
    cx.run_until_parked();
    assert!(
        matches!(next_command(&commands), Ok(SessionCommand::Rewind { checkpoint_id, .. }) if checkpoint_id == "checkpoint-2")
    );

    state.update(cx, |s, cx| {
        s.on_event(THREAD, ev::turn_end("turn-3", TurnStatus::Interrupted), cx);
        s.on_event(THREAD, completed(Some("the second prompt")), cx);
    });
    cx.run_until_parked();
    assert!(next_command(&commands).is_err(), "the queued message waits");
    let status = state.read(|s| s.session_status_snapshot(THREAD).unwrap());
    assert!(status.queue_held && status.queued_messages.len() == 1);

    state.dispatch_command(
        cx,
        3,
        Command::SendTurn {
            session_id: THREAD.into(),
            text: "the next message".into(),
            attachment_paths: Vec::new(),
        },
    );
    cx.run_until_parked();
    assert!(
        matches!(next_command(&commands), Ok(SessionCommand::SendTurn { text, .. }) if text.contains("the next message"))
    );
    let status = state.read(|s| s.session_status_snapshot(THREAD).unwrap());
    assert!(!status.queue_held);
    let texts: Vec<_> = status
        .queued_messages
        .iter()
        .map(|m| m.text.as_str())
        .collect();
    assert_eq!(texts, ["the next message", "queued behind the turn"]);
}

#[test]
fn a_rewind_answered_without_the_prompt_refills_the_one_tcode_stored() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-rewind-stored-prompt");
    let cwd = store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let (tx, commands) = smol::channel::unbounded();
    state.update(cx, |s, cx| {
        install(s, ProviderKind::Codex, cwd, Some(tx));
        for (i, prompt) in [(1, "the first prompt"), (2, "the second prompt")] {
            s.record_user_message(THREAD, prompt, &[], None, &[], cx);
            let tid = format!("turn-{i}");
            for ev in [
                ev::turn_started(&tid),
                ev::turn_done(&tid),
                AgentEvent::TurnCheckpoint {
                    turn_id: tid,
                    checkpoint_id: format!("checkpoint-{i}"),
                },
            ] {
                s.record_event(THREAD, &ev, cx);
            }
        }
    });
    state.dispatch_command(cx, 1, rewind_cmd("phone"));
    cx.run_until_parked();
    assert!(
        matches!(next_command(&commands), Ok(SessionCommand::Rewind { checkpoint_id, .. }) if checkpoint_id == "checkpoint-2")
    );
    cx.drain_outgoing();
    state.update(cx, |s, cx| s.on_event(THREAD, completed(None), cx));
    cx.run_until_parked();
    assert_eq!(
        drain_prefills(cx),
        [("phone".into(), "the second prompt".into())]
    );
}

#[test]
fn a_history_window_never_begins_inside_turns_a_rewind_took_out() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-rewind-window");
    let cwd = store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let (tx, _commands) = smol::channel::unbounded();
    state.update(cx, |s, cx| {
        install(s, ProviderKind::ClaudeCode, cwd, Some(tx));
        for i in 1..=3 {
            let tid = format!("turn-{i}");
            let prompt = format!("prompt-{i}");
            s.record_event(THREAD, &ev::user(&prompt, &prompt), cx);
            s.record_event(THREAD, &ev::turn_started(&tid), cx);
            let cp = AgentEvent::TurnCheckpoint {
                turn_id: tid.clone(),
                checkpoint_id: format!("checkpoint-{i}"),
            };
            s.record_event(THREAD, &cp, cx);
            if i == 3 {
                for line in 0..500 {
                    s.record_event(
                        THREAD,
                        &AgentEvent::Warning {
                            message: format!("line {line}"),
                        },
                        cx,
                    );
                }
            }
            s.record_event(THREAD, &ev::turn_done(&tid), cx);
        }
        s.record_event(THREAD, &completed(Some("prompt-2")), cx);
    });
    cx.run_until(|s| s.event_records.contains_key(THREAD));
    cx.drain_outgoing();
    state.deliver(
        cx,
        7,
        ClientPayload::Subscribe(Subscription::new(Topic::SessionEvents {
            session_id: THREAD.into(),
        })),
    );
    let records = cx.run_until_sent(|m| match m {
        HostMessage::Event(EventEnvelope {
            request_id: Some(7),
            event: ServerEvent::SessionSnapshot { records, .. },
            ..
        }) => Some(records.clone()),
        _ => None,
    });
    let window = tcode_core::session::Timeline::fold_stored(&records.0);
    let live: Vec<&str> = window
        .entries
        .iter()
        .map(|e| e.id.as_str())
        .filter(|id| id.starts_with("prompt-"))
        .collect();
    assert_eq!(live, ["prompt-1"]);
}

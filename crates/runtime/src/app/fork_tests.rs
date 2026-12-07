use agent::{AgentEvent, ForkPoint, ItemContent, ItemStatus, ProviderKind, RewindMode, ThreadItem};
use serde_json::{Value, json};
use tcode_core::project::SessionMeta;
use tcode_core::session::EntryContent;
use tcode_protocol::{Command, CommandResponse, ProtocolError};

use super::*;
use crate::app::scripted_provider;
use crate::app::test_support::*;
use agent::test_support::ev;

const SOURCE: &str = "source";

fn setup_host(name: &str, cx: &mut TestAppContext) -> (TestStore, PathBuf, TestEntity) {
    let store = TestStore::new(name);
    let cwd = store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    (store, cwd, state)
}

fn install(state: &mut AppState, id: &str, provider: ProviderKind, cwd: PathBuf, cx: &mut HostCx) {
    let mut meta = SessionMeta::new(provider, cwd, None);
    meta.id = id.into();
    meta.title = "The source".into();
    meta.resume_cursor = Some(agent::ResumeCursor(json!({ "session_id": "native" })));
    state.sessions.push(meta.clone());
    state.persist_meta(&meta, cx);
    state
        .residents
        .live
        .insert(meta.id.clone(), ActiveSession::new(meta, false, Vec::new()));
}

fn turn(
    state: &mut AppState,
    id: &str,
    cx: &mut HostCx,
    i: usize,
    prompt: &str,
    attachments: &[&str],
) {
    let tid = format!("turn-{i}");
    let user = AgentEvent::ItemCompleted(ThreadItem {
        id: format!("user-{i}"),
        parent_item_id: None,
        content: ItemContent::UserMessage {
            text: prompt.into(),
            attachments: attachments.iter().map(|p| (*p).to_owned()).collect(),
        },
    });
    for event in [
        user,
        ev::turn_started(&tid),
        AgentEvent::TurnCheckpoint {
            turn_id: tid.clone(),
            checkpoint_id: format!("checkpoint-{i}"),
        },
        ev::assistant(&format!("answer-{i}"), &format!("answer to {prompt}")),
        ev::turn_done(&tid),
    ] {
        state.record_event(id, &event, cx);
    }
}

fn rewound(checkpoint: &str, later_history: agent::LaterHistory, undo: Option<&str>) -> AgentEvent {
    AgentEvent::RewindCompleted {
        checkpoint_id: checkpoint.into(),
        mode: RewindMode::Conversation,
        prefill: None,
        prefill_attachments: Vec::new(),
        later_history,
        files: None,
        incomplete: None,
        undo_token: undo.map(str::to_owned),
    }
}

fn send(
    state: &TestEntity,
    cx: &mut TestAppContext,
    command: Value,
) -> Result<CommandResponse, ProtocolError> {
    state.command(cx, serde_json::from_value::<Command>(command).unwrap())
}

fn fork_at(id: &str, turn: usize, checkpoint: &str) -> Value {
    json!({"type": "fork_thread", "content": {"id": id, "at": {"turn": turn, "checkpoint_id": checkpoint}}})
}

fn forked(response: Result<CommandResponse, ProtocolError>) -> String {
    let Ok(CommandResponse::SessionId(Some(id))) = response else {
        panic!("{response:?}");
    };
    id
}

fn open_branch_of(id: &str, turn: usize, checkpoint: &str) -> Value {
    json!({"type": "open_rewound_branch", "content": {"session_id": id, "turn": turn, "checkpoint_id": checkpoint}})
}

fn prompts(session: &ActiveSession) -> Vec<String> {
    session
        .timeline
        .entries
        .iter()
        .filter_map(|e| match &e.content {
            EntryContent::Item(ItemContent::UserMessage { text, .. }) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn settled(cx: &mut TestAppContext, id: &str) {
    cx.run_until(|s| {
        s.residents
            .live
            .get(id)
            .is_some_and(|t| !t.timeline.entries.is_empty())
    });
    cx.run_until_parked();
}

#[test]
fn a_fork_through_a_turn_holds_it_and_what_came_before_and_leaves_the_source_alone() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-fork-at");
    let cwd = store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let scripted = scripted_provider(ProviderKind::ClaudeCode);
    let (launches, events) = (scripted.launches.clone(), scripted.events.clone());
    let state = cx.new_entity({
        let mut s = TestClientState::new((*store).clone());
        s.set_provider_launcher(scripted.launcher);
        s
    });
    state.update(cx, |s, cx| {
        install(s, SOURCE, ProviderKind::ClaudeCode, cwd.clone(), cx);
        turn(s, SOURCE, cx, 0, "first", &[]);
        turn(s, SOURCE, cx, 1, "second", &["/images/second.png"]);
        turn(s, SOURCE, cx, 2, "third", &[]);
        s.record_event(SOURCE, &ev::turn_started("turn-running"), cx);
    });
    cx.run_until_parked();
    let source_log = store.read_event_log(SOURCE).unwrap();

    let session_id = forked(send(&state, cx, fork_at(SOURCE, 1, "checkpoint-1")));
    settled(cx, &session_id);

    state.read(|s| {
        let fork = &s.residents.live[&session_id];
        assert_eq!(prompts(fork), ["first", "second"]);
        assert!(matches!(
            &fork.timeline.entries.last().unwrap().content,
            EntryContent::Item(ItemContent::AssistantMessage { text, .. }) if text == "answer to second"
        ));
        assert_eq!(fork.timeline.turns.len(), 2);
        assert_eq!(fork.meta.pending_fork, Some(ForkPoint::Before { checkpoint_id: "checkpoint-2".into() }));
        let origin = fork.meta.fork_origin.as_ref().unwrap();
        assert_eq!((origin.thread_id.as_str(), origin.title.as_str()), (SOURCE, "The source"));
        let src = &s.residents.live[SOURCE];
        assert_eq!(prompts(src), ["first", "second", "third"]);
        assert!(src.timeline.turn_running, "the source's turn runs on");
    });
    assert_eq!(store.read_event_log(SOURCE).unwrap(), source_log);

    send(&state, cx, json!({"type": "send_turn", "content": {"session_id": session_id, "text": "something else", "attachment_paths": []}})).unwrap();
    let launch = cx.run_until_recv(&launches);
    assert_eq!(
        launch.fork,
        Some(ForkPoint::Before {
            checkpoint_id: "checkpoint-2".into()
        })
    );
    assert_eq!(
        launch.resume,
        Some(agent::ResumeCursor(json!({ "session_id": "native" })))
    );
    drop(events);
}

#[test]
fn a_fork_through_a_turn_goes_only_where_the_harness_can() {
    #[derive(Clone, Copy)]
    enum Then {
        Nothing,
        Prompt { point: bool },
        InFlight,
    }
    const RUNNING: Then = Then::Prompt { point: true };
    let cx = &mut TestAppContext::default();
    let (_store, cwd, state) = setup_host("tcode-fork-at-refused", cx);
    for (case, (provider, turn_index, checkpoint, then, forks)) in [
        (
            ProviderKind::ClaudeCode,
            0,
            "checkpoint-0",
            Then::Nothing,
            true,
        ),
        (
            ProviderKind::ClaudeCode,
            1,
            "checkpoint-stale",
            Then::Nothing,
            false,
        ),
        (ProviderKind::Pi, 0, "checkpoint-0", Then::Nothing, true),
        (
            ProviderKind::Cursor,
            1,
            "checkpoint-1",
            Then::Nothing,
            false,
        ),
        (ProviderKind::ClaudeCode, 2, "checkpoint-2", RUNNING, false),
        (ProviderKind::ClaudeCode, 1, "checkpoint-1", RUNNING, true),
        (
            ProviderKind::ClaudeCode,
            1,
            "checkpoint-1",
            Then::Prompt { point: false },
            false,
        ),
        (
            ProviderKind::ClaudeCode,
            1,
            "checkpoint-1",
            Then::InFlight,
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("source-{case}");
        state.update(cx, |s, cx| {
            install(s, &id, provider, cwd.clone(), cx);
            turn(s, &id, cx, 0, "first", &[]);
            turn(s, &id, cx, 1, "second", &[]);
            match then {
                Then::Nothing => {}
                Then::InFlight => s.resident_mut(&id).unwrap().turn_in_flight = true,
                Then::Prompt { point } => {
                    s.record_event(&id, &ev::user("user-2", "third"), cx);
                    s.record_event(&id, &ev::turn_started("turn-2"), cx);
                    if point {
                        s.record_event(
                            &id,
                            &AgentEvent::TurnCheckpoint {
                                turn_id: "turn-2".into(),
                                checkpoint_id: "checkpoint-2".into(),
                            },
                            cx,
                        );
                    }
                }
            }
        });
        cx.run_until_parked();
        match send(&state, cx, fork_at(&id, turn_index, checkpoint)) {
            Ok(CommandResponse::SessionId(Some(_))) => assert!(forks, "{provider:?} {turn_index}"),
            Err(err) => {
                assert!(!forks, "{provider:?} {turn_index}");
                assert_eq!(err.code, "fork_unavailable");
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_fork_after_a_rewind_holds_what_the_rewind_left() {
    let cx = &mut TestAppContext::default();
    let (_store, cwd, state) = setup_host("tcode-fork-after-rewind", cx);
    state.update(cx, |s, cx| {
        install(s, SOURCE, ProviderKind::ClaudeCode, cwd.clone(), cx);
        turn(s, SOURCE, cx, 0, "first", &[]);
        turn(s, SOURCE, cx, 1, "taken out", &[]);
        s.record_event(
            SOURCE,
            &rewound("checkpoint-1", agent::LaterHistory::Truncated, None),
            cx,
        );
        turn(s, SOURCE, cx, 2, "sent again", &[]);
    });
    cx.run_until_parked();
    let session_id = forked(send(&state, cx, fork_at(SOURCE, 0, "checkpoint-0")));
    settled(cx, &session_id);
    state.read(|s| {
        let fork = &s.residents.live[&session_id];
        assert_eq!(prompts(fork), ["first"]);
        assert_eq!(fork.timeline.turns.len(), 2);
    });

    for (case, (later_history, undo, forks)) in [
        (agent::LaterHistory::Truncated, None, true),
        (
            agent::LaterHistory::HiddenUntilNextSend,
            Some("revert"),
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("unsent-{case}");
        state.update(cx, |s, cx| {
            install(s, &id, ProviderKind::ClaudeCode, cwd.clone(), cx);
            turn(s, &id, cx, 0, "first", &[]);
            turn(s, &id, cx, 1, "taken out", &[]);
            s.record_event(&id, &rewound("checkpoint-1", later_history, undo), cx);
        });
        cx.run_until_parked();
        assert_eq!(
            send(&state, cx, fork_at(&id, 0, "checkpoint-0")).is_ok(),
            forks,
            "{later_history:?}"
        );
    }
}

#[test]
fn a_fork_of_a_fork_not_started_keeps_its_point() {
    let cx = &mut TestAppContext::default();
    let (_store, cwd, state) = setup_host("tcode-fork-of-fork", cx);
    state.update(cx, |s, cx| {
        install(s, SOURCE, ProviderKind::ClaudeCode, cwd, cx);
        turn(s, SOURCE, cx, 0, "first", &[]);
        turn(s, SOURCE, cx, 1, "second", &[]);
    });
    cx.run_until_parked();
    let session_id = forked(send(&state, cx, fork_at(SOURCE, 0, "checkpoint-0")));
    settled(cx, &session_id);
    for command in [
        json!({"type": "fork_thread", "content": {"id": session_id}}),
        json!({"type": "fork_thread", "content": {"id": session_id, "at": {"turn": 0}}}),
    ] {
        let again = forked(send(&state, cx, command));
        settled(cx, &again);
        state.read(|s| {
            assert_eq!(
                s.residents.live[&again].meta.pending_fork,
                Some(ForkPoint::Before {
                    checkpoint_id: "checkpoint-1".into()
                })
            );
        });
    }
}

#[test]
fn the_branch_a_rewind_left_opens_as_a_thread_of_its_own_after_the_next_send() {
    const LEFT: &str = "/sessions/left.jsonl";
    let cx = &mut TestAppContext::default();
    let (store, cwd, state) = setup_host("tcode-open-branch", cx);
    state.update(cx, |s, cx| {
        install(s, SOURCE, ProviderKind::Pi, cwd, cx);
        turn(s, SOURCE, cx, 0, "first", &[]);
        turn(s, SOURCE, cx, 1, "second", &[]);
        turn(s, SOURCE, cx, 2, "third", &[]);
        s.record_event(
            SOURCE,
            &rewound("checkpoint-1", agent::LaterHistory::Branch, Some(LEFT)),
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(
        send(&state, cx, open_branch_of(SOURCE, 1, "checkpoint-1"))
            .unwrap_err()
            .code,
        "rewind_unavailable"
    );

    state.update(cx, |s, cx| {
        turn(s, SOURCE, cx, 3, "second, edited", &[]);
        turn(s, SOURCE, cx, 4, "and on", &[]);
    });
    cx.run_until_parked();
    let source_log = store.read_event_log(SOURCE).unwrap();
    let branch = forked(send(&state, cx, open_branch_of(SOURCE, 1, "checkpoint-1")));
    settled(cx, &branch);
    state.read(|s| {
        let thread = &s.residents.live[&branch];
        assert_eq!(prompts(thread), ["first", "second", "third"]);
        assert_eq!(
            thread.meta.pending_fork,
            Some(ForkPoint::Branch { token: LEFT.into() })
        );
        let origin = thread.meta.fork_origin.as_ref().unwrap();
        assert_eq!(
            (origin.thread_id.as_str(), origin.branch.as_deref()),
            (SOURCE, Some(LEFT))
        );
        assert_eq!(
            thread.timeline.turns[1].provider_checkpoint_id.as_deref(),
            Some("checkpoint-1")
        );
        assert_eq!(
            prompts(&s.residents.live[SOURCE]),
            ["first", "second, edited", "and on"]
        );
    });
    assert_eq!(store.read_event_log(SOURCE).unwrap(), source_log);
    assert_eq!(
        send(&state, cx, open_branch_of(SOURCE, 1, "checkpoint-1")).unwrap(),
        CommandResponse::SessionId(Some(branch))
    );

    let session_id = forked(send(&state, cx, fork_at(SOURCE, 1, "checkpoint-3")));
    settled(cx, &session_id);
    state.read(|s| {
        assert!(
            !s.residents.live[&session_id]
                .timeline
                .entries
                .iter()
                .any(|e| { matches!(&e.content, EntryContent::Rewound(r) if r.branch.is_some()) })
        );
    });
}

#[test]
fn a_rewind_that_left_no_branch_opens_nothing() {
    let cx = &mut TestAppContext::default();
    let (_store, cwd, state) = setup_host("tcode-no-branch", cx);
    for (case, (later_history, undo)) in [
        (agent::LaterHistory::Truncated, None),
        (agent::LaterHistory::HiddenUntilNextSend, Some("revert")),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("source-{case}");
        state.update(cx, |s, cx| {
            install(s, &id, ProviderKind::OpenCode, cwd.clone(), cx);
            turn(s, &id, cx, 0, "first", &[]);
            turn(s, &id, cx, 1, "second", &[]);
            s.record_event(&id, &rewound("checkpoint-1", later_history, undo), cx);
            turn(s, &id, cx, 2, "again", &[]);
        });
        cx.run_until_parked();
        assert_eq!(
            send(&state, cx, open_branch_of(&id, 1, "checkpoint-1"))
                .unwrap_err()
                .code,
            "rewind_unavailable"
        );
    }
}

#[test]
fn a_branch_opened_after_two_rewinds_cannot_return_to_the_earlier_one() {
    const EARLIER: &str = "/sessions/earlier.jsonl";
    const LATER: &str = "/sessions/later.jsonl";
    let cx = &mut TestAppContext::default();
    let (_store, cwd, state) = setup_host("tcode-two-rewinds", cx);
    state.update(cx, |s, cx| {
        install(s, SOURCE, ProviderKind::Pi, cwd, cx);
        turn(s, SOURCE, cx, 0, "first", &[]);
        turn(s, SOURCE, cx, 1, "second", &[]);
        turn(s, SOURCE, cx, 2, "third", &[]);
        s.record_event(
            SOURCE,
            &rewound("checkpoint-2", agent::LaterHistory::Branch, Some(EARLIER)),
            cx,
        );
        s.record_event(
            SOURCE,
            &rewound("checkpoint-1", agent::LaterHistory::Branch, Some(LATER)),
            cx,
        );
        turn(s, SOURCE, cx, 3, "second, edited", &[]);
    });
    cx.run_until_parked();

    let branch = forked(send(&state, cx, open_branch_of(SOURCE, 1, "checkpoint-1")));
    settled(cx, &branch);
    state.read(|s| {
        assert_eq!(
            s.residents.live[&branch].meta.pending_fork,
            Some(ForkPoint::Branch {
                token: LATER.into()
            })
        );
    });

    let undone = json!({"type": "undo_rewind", "content": {"session_id": branch, "checkpoint_id": "checkpoint-2"}});
    assert_eq!(
        send(&state, cx, undone).unwrap_err().code,
        "rewind_unavailable"
    );
    assert_eq!(
        send(&state, cx, fork_at(&branch, 1, "checkpoint-1"))
            .unwrap_err()
            .code,
        "fork_unavailable"
    );

    let open_earlier = open_branch_of(&branch, 2, "checkpoint-2");
    let earlier = forked(send(&state, cx, open_earlier.clone()));
    settled(cx, &earlier);
    state.read(|s| {
        assert_eq!(
            s.residents.live[&earlier].meta.pending_fork,
            Some(ForkPoint::Branch {
                token: EARLIER.into()
            })
        );
    });
    assert_eq!(
        send(&state, cx, open_earlier).unwrap(),
        CommandResponse::SessionId(Some(earlier))
    );
}

#[test]
fn the_branch_a_branch_thread_left_opens_again_as_a_thread_of_its_own() {
    const LEFT: &str = "/sessions/left.jsonl";
    let cx = &mut TestAppContext::default();
    let (_store, cwd, state) = setup_host("tcode-branch-left-again", cx);
    state.update(cx, |s, cx| {
        install(s, SOURCE, ProviderKind::Pi, cwd, cx);
        turn(s, SOURCE, cx, 0, "first", &[]);
        turn(s, SOURCE, cx, 1, "second", &[]);
        s.record_event(
            SOURCE,
            &rewound("checkpoint-1", agent::LaterHistory::Branch, Some(LEFT)),
            cx,
        );
        turn(s, SOURCE, cx, 2, "second, edited", &[]);
    });
    cx.run_until_parked();
    let branch = forked(send(&state, cx, open_branch_of(SOURCE, 1, "checkpoint-1")));
    settled(cx, &branch);

    let rewound_in_branch = open_branch_of(&branch, 1, "checkpoint-1");
    state.update(cx, |s, cx| {
        s.record_event(
            &branch,
            &rewound("checkpoint-1", agent::LaterHistory::Branch, Some(LEFT)),
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(
        send(&state, cx, open_branch_of(SOURCE, 1, "checkpoint-1")).unwrap(),
        CommandResponse::SessionId(Some(branch.clone()))
    );

    state.update(cx, |s, cx| {
        for event in [
            ev::user("branch-user", "second, again"),
            ev::turn_started("branch-turn"),
            ev::turn_done("branch-turn"),
        ] {
            s.record_event(&branch, &event, cx);
        }
    });
    cx.run_until_parked();
    let original = forked(send(&state, cx, open_branch_of(SOURCE, 1, "checkpoint-1")));
    assert_ne!(original, branch);
    settled(cx, &original);
    state.read(|s| {
        let thread = &s.residents.live[&original];
        assert_eq!(
            thread.meta.pending_fork,
            Some(ForkPoint::Branch { token: LEFT.into() })
        );
        assert_eq!(prompts(thread), ["first", "second"]);
    });
    assert_eq!(
        send(&state, cx, rewound_in_branch).unwrap(),
        CommandResponse::SessionId(Some(original.clone()))
    );
    assert_eq!(
        send(&state, cx, open_branch_of(SOURCE, 1, "checkpoint-1")).unwrap(),
        CommandResponse::SessionId(Some(original))
    );
}

#[test]
fn background_work_open_at_a_fork_point_ends_as_interrupted_in_the_fork() {
    fn status(session: &ActiveSession) -> (ItemStatus, bool) {
        session
            .timeline
            .entries
            .iter()
            .find_map(|e| match &e.content {
                EntryContent::Item(ItemContent::CommandExecution { status, .. }) => {
                    Some((*status, e.finished_ts.is_some()))
                }
                _ => None,
            })
            .unwrap()
    }
    let cx = &mut TestAppContext::default();
    let (store, cwd, state) = setup_host("tcode-fork-background", cx);
    for id in ["whole", "through"] {
        let command = match id {
            "whole" => json!({"type": "fork_thread", "content": {"id": id}}),
            _ => fork_at(id, 0, "checkpoint-0"),
        };
        state.update(cx, |s, cx| {
            install(s, id, ProviderKind::ClaudeCode, cwd.clone(), cx);
            let bg = AgentEvent::ItemStarted(ThreadItem {
                id: "serve".into(),
                parent_item_id: None,
                content: ItemContent::CommandExecution {
                    command: "serve".into(),
                    input: Vec::new(),
                    output: "listening".into(),
                    exit_code: None,
                    status: ItemStatus::InProgress,
                },
            });
            for event in [
                ev::user("user-0", "first"),
                ev::turn_started("turn-0"),
                AgentEvent::TurnCheckpoint {
                    turn_id: "turn-0".into(),
                    checkpoint_id: "checkpoint-0".into(),
                },
                bg,
                AgentEvent::ItemBackgrounded {
                    item_id: "serve".into(),
                    parent_item_id: None,
                },
                ev::turn_done("turn-0"),
            ] {
                s.record_event(id, &event, cx);
            }
            turn(s, id, cx, 1, "second", &[]);
        });
        cx.run_until_parked();
        let source_log = store.read_event_log(id).unwrap();

        let fork = forked(send(&state, cx, command));
        settled(cx, &fork);

        state.read(|s| {
            assert_eq!(
                status(&s.residents.live[&fork]),
                (ItemStatus::Interrupted, true)
            );
            assert_eq!(
                status(&s.residents.live[id]),
                (ItemStatus::InProgress, false)
            );
            assert!(s.residents.live[&fork].meta.pending_fork.is_some());
        });
        assert_eq!(store.read_event_log(id).unwrap(), source_log);
    }
}

use super::*;
use crate::test_support::stored as at;
use agent::assert_ev;
use agent::test_support::{ev, item};
use agent::{ApprovalDecision, ApprovalKind, FileChangeKind, RewindMode, RunPlace};
use serde_json::json;

fn s(ts: u64, t: ThreadItem) -> StoredEvent {
    at(ts, ev::started(t))
}
fn u(ts: u64, t: ThreadItem) -> StoredEvent {
    at(ts, ev::updated(t))
}
fn c(ts: u64, t: ThreadItem) -> StoredEvent {
    at(ts, ev::completed(t))
}
fn running(id: &str) -> ThreadItem {
    item::cmd(id, "ls", ItemStatus::InProgress)
}
fn ran(id: &str) -> ThreadItem {
    item::cmd(id, "ls", ItemStatus::Completed)
}
fn a_run(id: &str, status: ItemStatus) -> ThreadItem {
    item::workflow_run(id, &["Dust"], status)
}
fn run_agent(index: u64, status: ItemStatus) -> ThreadItem {
    item::run_agent("run", index, "shelf", status, RunPlace::default())
}
fn queued_agent(index: u64) -> ThreadItem {
    let place = RunPlace {
        queued: true,
        ..RunPlace::default()
    };
    item::run_agent("run", index, "shelf", ItemStatus::InProgress, place)
}
fn turn_started() -> AgentEvent {
    ev::turn_started("turn-1")
}
fn turn_done() -> AgentEvent {
    ev::turn_done("turn-1")
}
fn timing_of(events: Vec<StoredEvent>) -> Option<TurnTiming> {
    Timeline::fold_events(events).turns[0].timing
}

fn file_change_item(
    id: &str,
    parent: Option<&str>,
    path: &str,
    kind: FileChangeKind,
    diff: Option<&str>,
    status: ItemStatus,
) -> ThreadItem {
    let change = FileChange {
        path: path.into(),
        kind,
        diff: diff.map(str::to_string),
    };
    let content = ItemContent::FileChange {
        changes: vec![change],
        status,
        output: None,
        command: None,
    };
    ThreadItem::child(id, parent.map(str::to_string), content)
}

#[test]
fn latest_activity_follows_item_starts_and_updates_and_clears_on_turn_end() {
    let cmd = |status, output: &str| ItemContent::CommandExecution {
        command: "cargo   test\n  --locked".into(),
        input: Vec::new(),
        output: output.into(),
        exit_code: None,
        status,
    };
    let running_cmd = LatestActivity::Command {
        text: "cargo test --locked".into(),
    };
    let tool = LatestActivity::Tool {
        name: "mcp__tcode_control__read".into(),
        target: Some("src/lib.rs".into()),
    };
    let read_call = item::tool(
        "call",
        "mcp__tcode_control__read",
        json!({ "path": "src/lib.rs", "limit": 10 }),
        None,
        ItemStatus::InProgress,
    );
    let mut timeline = Timeline::default();
    for (i, (event, expected)) in [
        (turn_started(), None),
        (
            ev::started(item::reasoning("thought", "")),
            Some(LatestActivity::Thinking),
        ),
        (
            ev::delta("thought", DeltaKind::ReasoningText, "maybe"),
            Some(LatestActivity::Thinking),
        ),
        (
            ev::delta("text", DeltaKind::AssistantText, "Run"),
            Some(LatestActivity::Writing),
        ),
        (
            ev::delta("text", DeltaKind::AssistantText, "ning"),
            Some(LatestActivity::Writing),
        ),
        (
            ev::started(ThreadItem::new("cmd", cmd(ItemStatus::InProgress, ""))),
            Some(running_cmd.clone()),
        ),
        (
            ev::delta("cmd", DeltaKind::CommandOutput, "compiling\n"),
            Some(running_cmd.clone()),
        ),
        (
            ev::completed(ThreadItem::new("cmd", cmd(ItemStatus::Completed, "ok"))),
            Some(running_cmd),
        ),
        (ev::started(read_call), Some(tool.clone())),
        (
            ev::started(item::with_parent(item::reasoning("child", ""), "spawn")),
            Some(tool),
        ),
        (
            ev::started(item::subagent(
                "spawn",
                None,
                "explorer",
                "Audit the fold",
                ItemStatus::InProgress,
            )),
            Some(LatestActivity::Subagent {
                description: "Audit the fold".into(),
            }),
        ),
        (turn_done(), None),
        (
            ev::completed(ThreadItem::new("late", cmd(ItemStatus::Completed, ""))),
            None,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        timeline.apply_at(Some(i as u64), &event);
        assert_eq!(timeline.latest_activity(), expected, "after {event:?}");
    }

    let bash_call = |input| {
        ev::updated(item::tool(
            "call",
            "bash",
            input,
            None,
            ItemStatus::InProgress,
        ))
    };
    let mut clipped = Timeline::fold_events([turn_started(), bash_call(serde_json::Value::Null)]);
    assert_eq!(
        clipped.latest_activity(),
        Some(LatestActivity::Tool {
            name: "bash".into(),
            target: None
        })
    );
    clipped.apply_at(None, &bash_call(json!({ "command": "é".repeat(500) })));
    assert_eq!(
        clipped.latest_activity(),
        Some(LatestActivity::Tool {
            name: "bash".into(),
            target: Some("é".repeat(160))
        })
    );

    let long_cmd = LatestActivity::Command {
        text: "docker test".into(),
    };
    let cmd_done = |id: &str, c: &str| ev::completed(item::cmd_done(id, c, "", Some(0)));
    let mut interim = Timeline::default();
    for (event, expected) in [
        (turn_started(), None),
        (
            ev::started(item::cmd("long", "docker test", ItemStatus::InProgress)),
            Some(long_cmd.clone()),
        ),
        (
            ev::delta("msg-1", DeltaKind::AssistantText, "Waiting for the build."),
            Some(long_cmd.clone()),
        ),
        (cmd_done("check", "rg summary"), Some(long_cmd.clone())),
        (
            ev::started(item::reasoning("thought", "Checking progress")),
            Some(LatestActivity::Thinking),
        ),
        (
            ev::delta("msg-2", DeltaKind::AssistantText, "Still waiting."),
            Some(long_cmd),
        ),
        (
            AgentEvent::ItemBackgrounded {
                item_id: "long".into(),
                parent_item_id: None,
            },
            Some(LatestActivity::Writing),
        ),
    ] {
        interim.apply_at(None, &event);
        assert_eq!(interim.latest_activity(), expected, "after {event:?}");
    }
}

#[test]
fn an_item_seen_starting_keeps_when_it_finished() {
    let read = |id: &str, status| {
        let out = (status == ItemStatus::Completed).then_some("1\tfn main() {}");
        item::tool(
            id,
            "Read",
            json!({ "file_path": "src/lib.rs" }),
            out,
            status,
        )
    };
    let timeline = Timeline::fold_events([
        ev::turn_started("turn").into(),
        s(1_000, read("seen", ItemStatus::InProgress)),
        c(3_400, read("seen", ItemStatus::Completed)),
        c(5_000, read("whole", ItemStatus::Completed)),
    ]);
    let times: Vec<_> = timeline
        .entries
        .iter()
        .map(|e| (e.id.as_str(), e.ts, e.finished_ts))
        .collect();
    assert_eq!(
        times,
        [
            ("seen", Some(1_000), Some(3_400)),
            ("whole", Some(5_000), None)
        ]
    );
}

#[test]
fn a_plan_streams_into_one_entry_and_feedback_on_it_reads_as_the_users_words() {
    let mut timeline = Timeline::default();
    let plan = |md: &str| {
        ThreadItem::new(
            "plan-1",
            ItemContent::Plan {
                markdown: md.into(),
            },
        )
    };
    let approval = AgentEvent::ApprovalRequested(ApprovalRequest {
        id: "decide".into(),
        parent_item_id: None,
        turn_id: Some("turn-1".into()),
        kind: ApprovalKind::Plan {
            item_id: "plan-1".into(),
            markdown: "# Plan\n\n1. Step".into(),
        },
        reason: None,
        blocked_path: None,
        options: Vec::new(),
    });
    for ev in [
        turn_started(),
        ev::started(plan("")),
        ev::delta("plan-1", DeltaKind::AssistantText, "# Plan"),
        ev::completed(plan("# Plan\n\n1. Step")),
        approval,
    ] {
        timeline.apply_at(None, &ev);
    }
    assert_eq!(timeline.pending_approvals.len(), 1);
    let resolved = AgentEvent::ApprovalResolved {
        request_id: "decide".into(),
        decision: ApprovalDecision::Feedback("Split step one".into()),
    };
    timeline.apply_at(Some(5), &resolved);
    assert!(timeline.pending_approvals.is_empty());
    let contents: Vec<_> = timeline
        .entries
        .iter()
        .map(|e| (&e.content, e.turn))
        .collect();
    assert_ev!(
        contents.as_slice(),
        [
            (EntryContent::Item(ItemContent::Plan { markdown }), 0),
            (EntryContent::Feedback { text }, 0),
        ] if markdown == "# Plan\n\n1. Step" && text == "Split step one"
    );
}

#[test]
fn usage_replay_without_timestamps_keeps_turn_totals_and_known_capacity() {
    let usage = |processed| TokenUsage {
        freshness: agent::ContextFreshness::Current,
        used_tokens: Some(550),
        turn_processed_tokens: processed,
        ..Default::default()
    };
    let end = |id: &str, status, processed| AgentEvent::TurnCompleted {
        turn_id: id.into(),
        status,
        usage: Some(usage(processed)),
    };
    let timeline = Timeline::fold_events([
        ev::turn_started("one"),
        AgentEvent::TokenUsage(TokenUsage {
            context_window: Some(1_000_000),
            ..usage(None)
        }),
        end("one", TurnStatus::Completed, Some(100)),
        ev::turn_started("two"),
        AgentEvent::TokenUsage(usage(None)),
        end("two", TurnStatus::Interrupted, Some(20)),
    ]);
    let u = timeline.usage.unwrap();
    assert_eq!(
        (
            u.total_processed_tokens,
            u.context_window,
            timeline.turns.len()
        ),
        (Some(120), Some(1_000_000), 2)
    );
}

#[test]
fn provider_relay_marker_folds_before_the_next_user_message() {
    let relay = AgentEvent::ProviderRelay {
        from_provider: agent::ProviderKind::ClaudeCode,
        from_model: Some("opus".into()),
        to_provider: agent::ProviderKind::Codex,
        to_model: Some("gpt-5".into()),
        prompt: None,
        moved_from: None,
        left: None,
        dual: None,
    };
    let timeline = Timeline::fold_events([
        ev::user("u1", "before"),
        turn_done(),
        relay,
        ev::user("u2", "after"),
    ]);
    assert_eq!(timeline.turns.len(), 2);
    assert_ev!(
        timeline.entries[1].content,
        EntryContent::ProviderRelay {
            from_provider: agent::ProviderKind::ClaudeCode,
            to_provider: agent::ProviderKind::Codex,
            ..
        }
    );
    assert_eq!(timeline.entries[1].turn, timeline.entries[2].turn);
    assert_ev!(&timeline.entries[2].content, EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "after");
}

#[test]
fn repeated_compacting_status_announces_one_compaction() {
    let ing = || {
        AgentEvent::ContextCompacted(agent::Compaction {
            in_progress: true,
            ..Default::default()
        })
    };
    let ed = || {
        AgentEvent::ContextCompacted(agent::Compaction {
            trigger: Some("auto".into()),
            ..Default::default()
        })
    };
    let tl = Timeline::fold_events([
        ev::user("u1", "go"),
        ing(),
        ing(),
        ing(),
        ed(),
        ing(),
        ing(),
        ed(),
    ]);
    let flags: Vec<bool> = tl
        .entries
        .iter()
        .filter_map(|e| match &e.content {
            EntryContent::ContextCompacted(c) => Some(c.in_progress),
            _ => None,
        })
        .collect();
    assert_eq!(flags, [true, false, true, false]);
}

fn checkpointed_turns(count: usize) -> Vec<AgentEvent> {
    (1..=count)
        .flat_map(|i| {
            let tid = format!("turn-{i}");
            [
                ev::user(&format!("user-{i}"), &format!("prompt {i}")),
                ev::turn_started(&tid),
                AgentEvent::TurnCheckpoint {
                    turn_id: tid.clone(),
                    checkpoint_id: format!("checkpoint-{i}"),
                },
                ev::turn_done(&tid),
            ]
        })
        .collect()
}

fn divider(timeline: &Timeline) -> &Rewound {
    timeline
        .entries
        .iter()
        .rev()
        .find_map(|e| match &e.content {
            EntryContent::Rewound(r) => Some(&**r),
            _ => None,
        })
        .expect("the rewind left a divider")
}

#[test]
fn provider_conversation_rewind_is_an_append_only_timeline_marker() {
    let mut events = checkpointed_turns(3);
    let rw: AgentEvent = serde_json::from_str(r#"{"type":"rewind_completed","checkpoint_id":"checkpoint-2","mode":"conversation","prefill":"prompt 2"}"#).unwrap();
    events.push(rw);
    let mut timeline = Timeline::fold_events(events);
    assert_eq!(timeline.turns.len(), 2);
    assert_ev!(&timeline.entries[0].content, EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "prompt 1");
    assert_eq!(
        timeline.turns[0].provider_checkpoint_id.as_deref(),
        Some("checkpoint-1")
    );
    let rewound = divider(&timeline);
    assert_eq!(rewound.removed_turns, 2);
    assert!(rewound.undo_token.is_none());
    assert_ev!(&rewound.removed[0].content, EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "prompt 2");

    timeline.apply_at(None, &ev::user("user-4", "replacement prompt"));
    assert_eq!(timeline.turns.len(), 2);
    assert_ev!(&timeline.entries[2].content, EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "replacement prompt");

    let mut shared_id_events = Vec::new();
    for (prompt, cp) in [("first", "uuid-first"), ("second", "uuid-second")] {
        shared_id_events.extend([
            ev::user(prompt, prompt),
            turn_started(),
            AgentEvent::TurnCheckpoint {
                turn_id: "turn-1".into(),
                checkpoint_id: cp.into(),
            },
            turn_done(),
        ]);
    }
    let cps: Vec<_> = Timeline::fold_events(shared_id_events)
        .turns
        .iter()
        .map(|t| t.provider_checkpoint_id.clone())
        .collect();
    assert_eq!(cps, [Some("uuid-first".into()), Some("uuid-second".into())]);
}

fn undoable_rewind(checkpoint: &str) -> AgentEvent {
    AgentEvent::RewindCompleted {
        checkpoint_id: checkpoint.into(),
        mode: RewindMode::FilesAndConversation,
        prefill: None,
        prefill_attachments: Vec::new(),
        later_history: agent::LaterHistory::HiddenUntilNextSend,
        files: None,
        incomplete: None,
        undo_token: Some("revert".into()),
    }
}

#[test]
fn an_undoable_rewind_is_undone_until_a_message_is_sent() {
    let mut events = checkpointed_turns(3);
    events.push(undoable_rewind("checkpoint-2"));
    let mut timeline = Timeline::fold_events(events.clone());
    let mut boundaries = TurnBoundaries::default();
    for e in &events {
        boundaries.apply(e);
    }
    assert_eq!(divider(&timeline).undo_token.as_deref(), Some("revert"));

    let undone = AgentEvent::RewindUndone {
        checkpoint_id: "checkpoint-2".into(),
    };
    timeline.apply_at(None, &undone);
    boundaries.apply(&undone);
    let before = Timeline::fold_events(checkpointed_turns(3));
    assert_eq!(
        (&timeline.entries, &timeline.turns),
        (&before.entries, &before.turns)
    );
    assert_eq!(boundaries.len(), 3);

    events.push(ev::user("user-4", "replacement prompt"));
    let mut timeline = Timeline::fold_events(events);
    assert!(divider(&timeline).undo_token.is_none());
    timeline.apply_at(None, &undone);
    assert_eq!(timeline.turns.len(), 2);
}

#[test]
fn a_rewind_to_a_steer_keeps_the_turn_before_it() {
    let steer = |id: &str, checkpoint: &str| {
        [
            AgentEvent::SteerRequested {
                request_id: id.into(),
                text: format!("also {id}"),
                attachments: Vec::new(),
            },
            AgentEvent::SteerAccepted {
                request_id: id.into(),
            },
            AgentEvent::SteerCheckpoint {
                request_id: id.into(),
                checkpoint_id: checkpoint.into(),
            },
        ]
    };
    let mut events = checkpointed_turns(1);
    events.truncate(3);
    events.extend(steer("steer-1", "steer-checkpoint"));
    events.push(ev::assistant("reply", "done"));
    events.extend(steer("steer-2", "later-steer-checkpoint"));
    events.push(turn_done());
    let before = Timeline::fold_events(events.clone());
    let rewind = |cp: &str, undo: Option<&str>| AgentEvent::RewindCompleted {
        checkpoint_id: cp.into(),
        mode: RewindMode::Conversation,
        prefill: None,
        prefill_attachments: Vec::new(),
        later_history: agent::LaterHistory::HiddenUntilNextSend,
        files: None,
        incomplete: None,
        undo_token: undo.map(str::to_owned),
    };

    let mut cut = events.clone();
    cut.push(rewind("steer-checkpoint", None));
    let mut timeline = Timeline::fold_events(cut);
    assert_ev!(&timeline.entries[0].content, EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "prompt 1");
    assert_eq!(timeline.entries[0].turn, 0);
    let rewound = divider(&timeline);
    assert_eq!((rewound.removed_turns, rewound.removed.len()), (0, 3));
    assert!(timeline.turns[0].steer_checkpoints.is_empty());
    assert_eq!(timeline.turns.len(), 2);
    timeline.apply_at(None, &rewind("later-steer-checkpoint", None));
    assert_eq!(timeline.turns.len(), 2);

    events.push(rewind("steer-checkpoint", Some("revert")));
    let mut timeline = Timeline::fold_events(events);
    timeline.apply_at(
        None,
        &AgentEvent::RewindUndone {
            checkpoint_id: "steer-checkpoint".into(),
        },
    );
    assert_eq!(
        (&timeline.entries, &timeline.turns),
        (&before.entries, &before.turns)
    );
}

#[test]
fn turn_file_snapshots_merge_and_attach_by_turn_id() {
    for (label, parent, status, included) in [
        ("completed", None, ItemStatus::Completed, true),
        ("failed", None, ItemStatus::Failed, false),
        ("in progress", None, ItemStatus::InProgress, false),
        ("child", Some("spawn-1"), ItemStatus::Completed, false),
    ] {
        let mut tl = Timeline::fold_events([ev::user("user-1", "edit it"), turn_started()]);
        for (id, path, diff) in [
            (
                "edit-1",
                "src/lib.rs",
                "--- a/src/lib.rs\n+++ b/src/lib.rs\n-old\n+middle\n",
            ),
            ("edit-2", "other.rs", "-gone\n+new\n"),
            ("edit-3", "src/lib.rs", "-middle\n-final\n+replacement\n"),
        ] {
            tl.apply_at(
                None,
                &ev::completed(file_change_item(
                    id,
                    parent,
                    path,
                    FileChangeKind::Modify,
                    Some(diff),
                    status,
                )),
            );
        }
        assert_eq!(tl.turns[0].changes.is_some(), included, "{label}");
        if let Some(cs) = &tl.turns[0].changes {
            assert_eq!(cs.completeness, ChangeCompleteness::Partial);
            let pairs: Vec<_> = cs
                .changes
                .iter()
                .map(|c| (c.path.as_str(), c.diff.as_deref()))
                .collect();
            let expected_diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n-old\n+middle\n-middle\n-final\n+replacement\n";
            assert_eq!(
                pairs,
                [
                    ("src/lib.rs", Some(expected_diff)),
                    ("other.rs", Some("-gone\n+new\n"))
                ],
                "{label}"
            );
        }
    }

    let path = "/tmp/tcode-outside-workspace.txt";
    let tl = Timeline::fold_events([
        ev::user("user-1", "write it"),
        ev::started(file_change_item(
            "write-external",
            None,
            path,
            FileChangeKind::Create,
            Some("+visible diff"),
            ItemStatus::InProgress,
        )),
        ev::completed(file_change_item(
            "write-external",
            None,
            path,
            FileChangeKind::Create,
            None,
            ItemStatus::Completed,
        )),
    ]);
    let cs = tl.turns[0].changes.as_ref().unwrap();
    assert_eq!(
        (
            cs.changes.len(),
            cs.changes[0].path.as_str(),
            cs.changes[0].diff.as_deref()
        ),
        (1, path, Some("+visible diff"))
    );

    let mut exact = Timeline::fold_events([
        ev::user("user-1", "edit it"),
        turn_started(),
        ev::completed(file_change_item(
            "edit-1",
            None,
            "src/lib.rs",
            FileChangeKind::Modify,
            Some("-intermediate\n+value\n"),
            ItemStatus::Completed,
        )),
    ]);
    exact.apply_at(
        None,
        &AgentEvent::TurnChangesUpdated {
            turn_id: "turn-1".into(),
            changes: vec![FileChange {
                path: "src/lib.rs".into(),
                kind: FileChangeKind::Modify,
                diff: Some("-before\n+after\n".into()),
            }],
            completeness: ChangeCompleteness::Exact,
        },
    );
    exact.apply_at(
        None,
        &ev::completed(file_change_item(
            "edit-2",
            None,
            "late.txt",
            FileChangeKind::Create,
            Some("+late\n"),
            ItemStatus::Completed,
        )),
    );
    let exact_cs = exact.turns[0].changes.as_ref().unwrap();
    assert_eq!(
        (
            exact_cs.completeness,
            exact_cs.changes.len(),
            exact_cs.changes[0].path.as_str(),
            exact_cs.changes[0].diff.as_deref()
        ),
        (
            ChangeCompleteness::Exact,
            1,
            "src/lib.rs",
            Some("-before\n+after\n")
        )
    );

    let mut delayed = Timeline::fold_events([
        ev::user("user-1", "first"),
        turn_started(),
        turn_done(),
        ev::user("user-2", "second"),
        ev::turn_started("turn-2"),
    ]);
    delayed.apply_at(
        None,
        &AgentEvent::TurnChangesUpdated {
            turn_id: "turn-1".into(),
            changes: vec![FileChange {
                path: "first.txt".into(),
                kind: FileChangeKind::Create,
                diff: Some("+first\n".into()),
            }],
            completeness: ChangeCompleteness::Exact,
        },
    );
    assert_eq!(
        delayed.turns[0].changes.as_ref().unwrap().changes[0].path,
        "first.txt"
    );
    assert!(delayed.turns[1].changes.is_none());
}

#[test]
fn steering_acceptance_rejection_and_replay_ordering() {
    let request = AgentEvent::SteerRequested {
        request_id: "steer-a".into(),
        text: "change direction".into(),
        attachments: Vec::new(),
    };
    let mut tl =
        Timeline::fold_events([ev::user("user-a", "start"), turn_started(), request.clone()]);
    assert_ev!(&tl.entries[1].content, EntryContent::Steer { text, status: SteeringStatus::Pending, .. } if text == "change direction");
    tl.apply_at(
        None,
        &AgentEvent::SteerAccepted {
            request_id: "steer-b".into(),
        },
    );
    assert_ev!(
        tl.entries[1].content,
        EntryContent::Steer {
            status: SteeringStatus::Pending,
            ..
        }
    );
    let accepted = AgentEvent::SteerAccepted {
        request_id: "steer-a".into(),
    };
    tl.apply_at(None, &accepted);
    assert_ev!(
        tl.entries[1].content,
        EntryContent::Steer {
            status: SteeringStatus::Accepted,
            ..
        }
    );
    let replayed = Timeline::fold_events([
        ev::user("user-a", "start"),
        turn_started(),
        request,
        accepted,
    ]);
    assert_ev!(
        replayed.entries[1].content,
        EntryContent::Steer {
            status: SteeringStatus::Accepted,
            ..
        }
    );

    let rej = [
        ev::user("user-a", "start"),
        turn_started(),
        AgentEvent::SteerRequested {
            request_id: "steer-a".into(),
            text: "late".into(),
            attachments: Vec::new(),
        },
        turn_done(),
        AgentEvent::SteerRejected {
            request_id: "steer-a".into(),
        },
    ];
    let mut live_rej = Timeline::fold_events(rej[..4].iter().cloned());
    assert!(live_rej.entries.iter().any(|e| e.id == "steer-a"));
    live_rej.apply_at(None, &rej[4]);
    assert!(!live_rej.entries.iter().any(|e| e.id == "steer-a"));
    assert!(
        !Timeline::fold_events(rej)
            .entries
            .iter()
            .any(|e| e.id == "steer-a")
    );

    let ordered = vec![
        ev::user("user-a", "start"),
        turn_started(),
        AgentEvent::SteerRequested {
            request_id: "S".into(),
            text: "change direction".into(),
            attachments: Vec::new(),
        },
        ev::assistant("A", "A"),
        ev::assistant("B", "B"),
        AgentEvent::SteerAccepted {
            request_id: "S".into(),
        },
        ev::assistant("C", "C"),
        ev::assistant("D", "D"),
    ];
    let mut live = Timeline::default();
    for e in &ordered {
        live.apply_at(None, e);
    }
    let replayed = Timeline::fold_events(ordered);
    fn ids(tl: &Timeline) -> Vec<&str> {
        tl.entries.iter().map(|e| e.id.as_str()).collect()
    }
    assert_eq!(ids(&live), ["user-a", "A", "B", "S", "C", "D"]);
    assert_eq!(ids(&replayed), ids(&live));
    assert_ev!(
        live.entries[3].content,
        EntryContent::Steer {
            status: SteeringStatus::Accepted,
            ..
        }
    );
    assert_ev!(
        replayed.entries[3].content,
        EntryContent::Steer {
            status: SteeringStatus::Accepted,
            ..
        }
    );
    assert_eq!(replayed.entries[3].turn, live.entries[3].turn);
}

#[test]
fn streamed_item_snapshots_preserve_partial_text_and_accept_rewrites() {
    for kind in [
        DeltaKind::AssistantText,
        DeltaKind::ReasoningText,
        DeltaKind::CommandOutput,
    ] {
        let snapshot = |text: &str| {
            ev::updated(match kind {
                DeltaKind::AssistantText => item::assistant("msg", text),
                DeltaKind::ReasoningText => item::reasoning("msg", text),
                DeltaKind::CommandOutput => item::cmd_done("msg", "echo hi", text, Some(0)),
            })
        };
        let mut tl = Timeline::fold_events([
            ev::delta("msg", kind, "第一段\n"),
            ev::delta("msg", kind, "second"),
        ]);
        for (incoming, expected) in [
            ("第一段\n", "第一段\nsecond"),
            ("", "第一段\nsecond"),
            ("第一段\nsecond", "第一段\nsecond"),
            ("rewritten", "rewritten"),
        ] {
            tl.apply_at(None, &snapshot(incoming));
            assert_eq!(tl.entries.len(), 1);
            let text = match &tl.entries[0].content {
                EntryContent::Item(
                    ItemContent::AssistantMessage { text, .. } | ItemContent::Reasoning { text },
                ) => text,
                EntryContent::Item(ItemContent::CommandExecution {
                    command,
                    output,
                    exit_code,
                    status,
                    ..
                }) => {
                    assert_eq!(
                        (command.as_str(), *exit_code, *status),
                        ("echo hi", Some(0), ItemStatus::Completed)
                    );
                    output
                }
                other => panic!("unexpected item: {other:?}"),
            };
            assert_eq!(text, expected, "{kind:?}: snapshot {incoming:?}");
        }
    }
}

#[test]
fn timestamps_and_turn_grouping_fold_across_two_exchanges() {
    let end = AgentEvent::TurnCompleted {
        turn_id: "t1".into(),
        status: TurnStatus::Completed,
        usage: Some(TokenUsage {
            input_tokens: Some(3355),
            output_tokens: Some(17),
            ..Default::default()
        }),
    };
    let mut tl = Timeline::fold_events([
        at(
            999_900,
            AgentEvent::SessionStarted {
                provider_session_id: "78b7774c".into(),
                resume: ResumeCursor(json!({ "session_id": "78b7774c" })),
                model: Some("claude-opus-4-8".into()),
            },
        ),
        at(1_000_000, ev::user("u1", "first")),
        at(1_000_500, ev::turn_started("t1")),
        at(1_001_000, ev::delta("a1", DeltaKind::AssistantText, "Hi! ")),
        at(
            1_001_500,
            ev::delta("a1", DeltaKind::AssistantText, "How can I help you today?"),
        ),
        at(
            1_002_000,
            ev::assistant("a1", "Hi! How can I help you today?"),
        ),
        at(1_005_500, end),
    ]);
    assert_eq!(tl.entries.len(), 2);
    assert_ev!(&tl.entries[0].content, EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "first");
    assert_ev!(&tl.entries[1].content, EntryContent::Item(ItemContent::AssistantMessage { text, .. }) if text == "Hi! How can I help you today?");
    assert!(!tl.turn_running);
    assert_eq!(tl.last_turn_status, Some(TurnStatus::Completed));
    assert_eq!(tl.usage.as_ref().unwrap().output_tokens, Some(17));
    assert_eq!(tl.model.as_deref(), Some("claude-opus-4-8"));
    assert_eq!(
        tl.resume,
        Some(ResumeCursor(json!({ "session_id": "78b7774c" })))
    );
    assert_eq!(tl.first_user_message(), Some("first"));

    tl.apply_stored(&at(2_000_000, ev::user("u2", "second")));
    tl.apply_stored(&at(2_000_400, ev::turn_started("t2")));
    assert_eq!(tl.turns.len(), 2);
    assert_eq!(
        (tl.turns[0].start_ts, tl.turns[0].end_ts, tl.turns[0].status),
        (
            Some(1_000_500),
            Some(1_005_500),
            Some(TurnStatus::Completed)
        )
    );
    assert!(!tl.turns[0].running && tl.turns[1].running && tl.turn_running);
    assert_eq!(
        (tl.entries[0].ts, tl.entries[0].turn, tl.entries[1].turn),
        (Some(1_000_000), 0, 0)
    );
    let u2 = tl
        .entries
        .iter()
        .find(|e| matches!(&e.content, EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "second"))
        .unwrap();
    assert_eq!(u2.turn, 1);

    let mut cold = tl.clone();
    cold.mark_idle();
    assert!(!cold.turn_running && cold.turns.iter().all(|t| !t.running));
}

#[test]
fn notices_errors_usage_limits_and_session_close_fold_into_timeline() {
    let mut start_err = Timeline::default();
    start_err.apply_at(
        Some(1_234),
        &AgentEvent::ProviderStartFailed {
            error: "spawn failed".into(),
        },
    );
    assert_eq!(start_err.entries[0].ts, Some(1_234));
    assert!(start_err.turns.get(start_err.entries[0].turn).is_some());
    assert_ev!(&start_err.entries[0].content, EntryContent::ProviderStartError { error } if error == "spawn failed");

    let mut warning = Timeline::default();
    warning.apply_at(
        Some(1_234),
        &AgentEvent::Warning {
            message: "config is deprecated".into(),
        },
    );
    assert!(warning.turns.get(warning.entries[0].turn).is_some());
    assert_ev!(&warning.entries[0].content, EntryContent::Warning { message } if message == "config is deprecated");

    let mut retries = Timeline::default();
    for (ts, ev) in [
        (
            1,
            AgentEvent::RequestRetry {
                message: "Reconnecting... 1/5".into(),
            },
        ),
        (
            2,
            AgentEvent::RequestRetry {
                message: "Reconnecting... 2/5".into(),
            },
        ),
        (
            3,
            AgentEvent::Warning {
                message: "fell back".into(),
            },
        ),
        (
            4,
            AgentEvent::RequestRetry {
                message: "Reconnecting... 1/5".into(),
            },
        ),
    ] {
        retries.apply_at(Some(ts), &ev);
    }
    let shown: Vec<_> = retries
        .entries
        .iter()
        .map(|e| match &e.content {
            EntryContent::RequestRetry { message } => message.as_str(),
            EntryContent::Warning { .. } => "warning",
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shown,
        ["Reconnecting... 2/5", "warning", "Reconnecting... 1/5"]
    );
    assert_ne!(retries.entries[0].id, retries.entries[2].id);

    let req = ApprovalRequest {
        id: "req".into(),
        parent_item_id: None,
        turn_id: None,
        kind: ApprovalKind::ExecCommand {
            command: "rm -rf /".into(),
            cwd: None,
            description: None,
        },
        reason: None,
        blocked_path: None,
        options: Vec::new(),
    };
    let mut tl = Timeline::fold_events([
        turn_started(),
        AgentEvent::ApprovalRequested(req),
        AgentEvent::Error {
            message: "boom".into(),
            fatal: true,
        },
        AgentEvent::UsageLimitReached { resets_at: 42 },
        AgentEvent::SessionClosed { reason: None },
    ]);
    assert!(!tl.turn_running && tl.pending_approvals.is_empty());
    assert_ev!(&tl.entries[0].content, EntryContent::Error { message, limit_resets_at: Some(42) } if message == "boom");
    let count = tl.entries.len();
    tl.apply_at(
        None,
        &AgentEvent::SessionClosed {
            reason: Some("codex app-server exited with exit status: 1\nstderr:\nboom".into()),
        },
    );
    assert_eq!(tl.entries.len(), count + 1);
    assert_ev!(&tl.entries.last().unwrap().content, EntryContent::Error { message, .. } if message.contains("stderr:\nboom"));
}

#[test]
fn parented_items_are_dropped_while_subagent_spawn_status_merges() {
    let mut spawn = item::subagent(
        "spawn",
        None,
        "general-purpose",
        "Ping test",
        ItemStatus::InProgress,
    );
    if let ItemContent::Subagent { model, .. } = &mut spawn.content {
        *model = Some("opus".into());
    }
    let child = item::with_parent(item::user("spawn:user-1", "ping"), "spawn");
    let completed = ThreadItem {
        content: ItemContent::Subagent {
            agent_type: "general-purpose".into(),
            description: "Ping test".into(),
            status: ItemStatus::Completed,
            summary: Some("pong".into()),
            model: None,
            effort: Some("high".into()),
            in_run: None,
        },
        ..spawn.clone()
    };
    let tl = Timeline::fold_events([
        ev::started(spawn),
        ev::completed(child),
        ev::completed(completed),
    ]);
    assert_eq!(tl.entries.len(), 1);
    assert_eq!(tl.entries[0].id, "spawn");
    assert_ev!(
        &tl.entries[0].content,
        EntryContent::Item(ItemContent::Subagent { status: ItemStatus::Completed, summary: Some(summary), model: Some(model), effort: Some(effort), .. })
            if summary == "pong" && model == "opus" && effort == "high"
    );
}

#[test]
fn a_runs_agents_join_its_entry_in_index_order_after_the_lead_moved_on() {
    let timeline = Timeline::fold_events([
        ev::user("u1", "Sweep"),
        turn_started(),
        ev::started(a_run("run", ItemStatus::InProgress)),
        ev::started(queued_agent(10)),
        turn_done(),
        ev::user("u2", "Meanwhile"),
        ev::turn_started("turn-2"),
        ev::started(run_agent(2, ItemStatus::InProgress)),
        ev::completed(run_agent(10, ItemStatus::Completed)),
    ]);
    let entries: Vec<_> = timeline.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(entries, ["u1", "run", "u2"]);
    let agents: Vec<_> = timeline
        .subagents()
        .map(|agent| (agent.run, agent.id, agent.content.status()))
        .collect();
    assert_eq!(
        agents,
        [
            (Some("run"), "run:2", Some(ItemStatus::InProgress)),
            (Some("run"), "run:10", Some(ItemStatus::Completed)),
        ]
    );
}

#[test]
fn a_run_agent_starts_when_it_leaves_the_queue_and_a_retry_has_not_ended() {
    let mut timeline = Timeline::default();
    let mut times = |event: StoredEvent| {
        timeline.apply_stored(&event);
        timeline
            .subagents()
            .next()
            .map(|agent| (agent.ts, agent.finished_ts))
    };
    times(s(500, a_run("run", ItemStatus::InProgress)));
    assert_eq!(times(s(1_000, queued_agent(1))), Some((None, None)));
    assert_eq!(
        times(u(2_000, run_agent(1, ItemStatus::InProgress))),
        Some((Some(2_000), None))
    );
    assert_eq!(
        times(c(3_000, run_agent(1, ItemStatus::Failed))),
        Some((Some(2_000), Some(3_000)))
    );
    assert_eq!(
        times(u(4_000, run_agent(1, ItemStatus::InProgress))),
        Some((Some(2_000), None))
    );
}

#[test]
fn process_death_interrupts_a_run_not_yet_backgrounded_and_its_open_agents() {
    let mut timeline = Timeline::fold_events([
        ev::started(a_run("run", ItemStatus::InProgress)),
        ev::completed(run_agent(1, ItemStatus::Completed)),
        ev::started(run_agent(2, ItemStatus::InProgress)),
        ev::started(queued_agent(3)),
        ev::started(running("command")),
    ]);
    let interrupted = timeline.interrupted_process_work();
    let named: Vec<_> = interrupted
        .iter()
        .map(|item| {
            (
                item.id.as_str(),
                item.parent_item_id.as_deref(),
                item.content.status(),
            )
        })
        .collect();
    let stopped = Some(ItemStatus::Interrupted);
    assert_eq!(
        named,
        [
            ("run:2", Some("run"), stopped),
            ("run:3", Some("run"), stopped),
            ("run", None, stopped),
        ]
    );
    for item in interrupted {
        timeline.apply_at(None, &ev::completed(item));
    }
    assert!(timeline.interrupted_process_work().is_empty());
}

#[test]
fn a_run_whose_launch_was_rewound_is_not_shown_again() {
    let mut events = checkpointed_turns(1);
    events.extend([
        ev::started(a_run("run", ItemStatus::InProgress)),
        ev::started(run_agent(1, ItemStatus::InProgress)),
        undoable_rewind("checkpoint-1"),
    ]);
    let mut timeline = Timeline::fold_events(events);
    let shown = timeline.entries.clone();
    for event in [
        ev::updated(a_run("run", ItemStatus::InProgress)),
        ev::completed(run_agent(1, ItemStatus::Completed)),
        ev::completed(a_run("run", ItemStatus::Completed)),
    ] {
        timeline.apply_at(None, &event);
    }
    assert_eq!(timeline.entries, shown);
}

#[test]
fn a_stored_user_message_with_a_context_length_reads_as_its_whole_text() {
    let record = r#"{"type":"item_completed","id":"u1","content":{"kind":"user_message","text":"PREFIX\n\nvisible","context_len":8}}"#;
    let timeline = Timeline::fold_events([serde_json::from_str::<AgentEvent>(record).unwrap()]);
    assert_ev!(&timeline.entries[0].content, EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "PREFIX\n\nvisible");
}

#[test]
fn tool_timing_follows_lifecycle_including_updates_failures_and_reused_ids() {
    let web = |id| {
        ThreadItem::new(
            id,
            ItemContent::WebSearch {
                query: "rust union of intervals".into(),
            },
        )
    };
    let other = |id| {
        ThreadItem::new(
            id,
            ItemContent::Other {
                provider_kind: "customTool".into(),
                summary: "doing something".into(),
            },
        )
    };
    let sub = |id, st| item::subagent(id, None, "explore", "look around", st);
    let cases = [
        (
            "sequential",
            vec![
                s(1_000, running("a")),
                c(2_000, ran("a")),
                s(3_000, running("b")),
                c(4_000, ran("b")),
            ],
            2_000,
        ),
        (
            "overlapping and nested",
            vec![
                s(1_000, running("a")),
                s(1_500, sub("b", ItemStatus::InProgress)),
                s(1_800, running("c")),
                c(2_000, ran("c")),
                c(2_500, ran("a")),
                c(3_000, sub("b", ItemStatus::Completed)),
            ],
            2_000,
        ),
        (
            "updates and reused id",
            vec![
                s(1_000, running("a")),
                u(1_400, running("a")),
                u(2_200, running("a")),
                c(3_000, ran("a")),
                s(4_000, running("a")),
                c(4_500, ran("a")),
            ],
            2_500,
        ),
        (
            "missing start",
            vec![u(1_000, running("a")), c(2_500, ran("a"))],
            1_500,
        ),
        (
            "backward completion followed by clock recovery",
            vec![
                s(2_000, running("a")),
                c(1_000, ran("a")),
                s(3_000, running("b")),
                c(5_000, ran("b")),
            ],
            2_000,
        ),
        (
            "failed",
            vec![
                s(1_000, running("a")),
                u(2_000, item::cmd("a", "ls", ItemStatus::Failed)),
            ],
            1_000,
        ),
        (
            "start carries terminal status",
            vec![s(1_000, ran("a")), c(3_000, ran("a"))],
            2_000,
        ),
        (
            "an agent of a backgrounded run",
            vec![
                s(1_000, a_run("run", ItemStatus::InProgress)),
                at(
                    2_000,
                    AgentEvent::ItemBackgrounded {
                        item_id: "run".into(),
                        parent_item_id: None,
                    },
                ),
                s(2_000, run_agent(1, ItemStatus::InProgress)),
                c(5_000, run_agent(1, ItemStatus::Completed)),
            ],
            1_000,
        ),
        (
            "statusless web search",
            vec![s(2_000, web("a")), u(3_000, web("a")), c(4_500, web("a"))],
            2_500,
        ),
        (
            "statusless provider item",
            vec![
                s(2_000, other("a")),
                u(3_000, other("a")),
                c(4_500, other("a")),
            ],
            2_500,
        ),
    ];
    for (label, activity, expected_tool_ms) in cases {
        let mut events = vec![at(0, turn_started())];
        events.extend(activity);
        events.push(at(6_000, turn_done()));
        let timing = timing_of(events).unwrap_or_else(|| panic!("{label}: missing timing"));
        assert_eq!(
            (timing.total_ms, timing.tool_ms),
            (6_000, expected_tool_ms),
            "{label}"
        );
    }
}

#[test]
fn unobserved_unfinished_or_inconsistent_turns_have_no_timing_breakdown() {
    for (label, events) in [
        (
            "legacy",
            vec![
                ev::user("u", "hi").into(),
                turn_started().into(),
                ev::started(running("a")).into(),
                ev::completed(ran("a")).into(),
                turn_done().into(),
            ],
        ),
        (
            "untimed tool",
            vec![
                at(1_000, turn_started()),
                ev::started(running("a")).into(),
                ev::completed(ran("a")).into(),
                at(9_000, turn_done()),
            ],
        ),
        (
            "running",
            vec![at(1_000, turn_started()), s(2_000, running("a"))],
        ),
        (
            "no observed start",
            vec![
                at(1_000, ev::user("u", "go")),
                s(2_000, running("a")),
                c(3_000, ran("a")),
                at(9_000, turn_done()),
            ],
        ),
        (
            "untimed start",
            vec![
                at(1_000, ev::user("u", "go")),
                turn_started().into(),
                at(9_000, turn_done()),
            ],
        ),
        (
            "no end timestamp",
            vec![at(1_000, turn_started()), turn_done().into()],
        ),
        (
            "end before start",
            vec![at(9_000, turn_started()), at(1_000, turn_done())],
        ),
        (
            "tool beyond end",
            vec![
                at(0, turn_started()),
                s(1_000, running("a")),
                c(2_000, ran("a")),
                s(19_000, running("b")),
                c(25_000, ran("b")),
                at(20_000, turn_done()),
            ],
        ),
        (
            "assistant beyond end",
            vec![
                at(1_000, turn_started()),
                at(30_000, ev::assistant("a", "late")),
                at(20_000, turn_done()),
            ],
        ),
        (
            "reasoning beyond end",
            vec![
                at(1_000, turn_started()),
                at(30_000, ev::delta("r", DeltaKind::ReasoningText, "late")),
                at(20_000, turn_done()),
            ],
        ),
    ] {
        assert_eq!(timing_of(events), None, "{label}");
    }
    let tl = Timeline::fold_events([at(1_000, ev::user("u", "go")), at(9_000, turn_done())]);
    assert_eq!(
        (tl.turns[0].start_ts, tl.turns[0].timing),
        (Some(1_000), None)
    );
}

#[test]
fn timing_charges_only_tool_intervals_inside_the_observed_turn() {
    for (label, activity, expected_tool_ms) in [
        (
            "before turn",
            vec![
                s(1_100, running("a")),
                c(2_000, ran("a")),
                at(5_000, turn_started()),
            ],
            0,
        ),
        (
            "straddling start",
            vec![
                s(1_100, running("a")),
                at(5_000, turn_started()),
                c(6_000, ran("a")),
            ],
            1_000,
        ),
        (
            "unfinished tool",
            vec![at(5_000, turn_started()), s(6_000, running("a"))],
            3_000,
        ),
        (
            "model only",
            vec![
                at(5_000, turn_started()),
                at(6_000, ev::assistant("a", "answer")),
            ],
            0,
        ),
    ] {
        let mut events = vec![at(1_000, ev::user("u1", "go"))];
        events.extend(activity);
        events.push(at(9_000, turn_done()));
        let timing = timing_of(events).unwrap_or_else(|| panic!("{label}: missing timing"));
        assert_eq!(
            (timing.total_ms, timing.tool_ms),
            (4_000, expected_tool_ms),
            "{label}"
        );
    }
}

#[test]
fn a_turn_finalized_without_a_timestamp_rejects_later_tool_transitions() {
    for (label, first_end, first_timing) in [
        (
            "timed",
            Some(4_000),
            Some(TurnTiming {
                total_ms: 4_000,
                tool_ms: 1_000,
            }),
        ),
        ("untimed", None, None),
    ] {
        let mut tl = Timeline::fold_events([
            at(0, turn_started()),
            s(1_000, running("a")),
            c(2_000, ran("a")),
            StoredEvent {
                ts: first_end,
                ..turn_done().into()
            },
        ]);
        assert_eq!(tl.turns[0].timing, first_timing, "{label}");
        for ev in [
            s(4_500, running("ghost")),
            at(5_000, ev::user("u2", "again")),
            at(5_000, turn_started()),
            at(9_000, turn_done()),
        ] {
            tl.apply_stored(&ev);
        }
        assert_eq!(tl.turns.len(), 2, "{label}");
        assert_eq!(
            (tl.turns[0].timing, tl.turns[1].timing),
            (
                first_timing,
                Some(TurnTiming {
                    total_ms: 4_000,
                    tool_ms: 0
                })
            ),
            "{label}"
        );
    }
}

#[test]
fn served_model_change_sets_turn_meta_and_adds_one_divider() {
    for (requested, transitions, served, expected) in [
        (
            "requested",
            vec![
                ("served", Some("requested"), Some("capacity")),
                ("served", Some("requested"), Some("capacity")),
            ],
            "served",
            vec![(Some("requested"), "served", Some("capacity"))],
        ),
        (
            "claude-opus-5[1m]",
            vec![("claude-opus-5", None, None)],
            "claude-opus-5",
            vec![],
        ),
        (
            "claude-opus-5[1m]",
            vec![
                ("claude-opus-5", None, None),
                ("claude-opus-5[3m]", Some("claude-opus-5"), None),
            ],
            "claude-opus-5[3m]",
            vec![(Some("claude-opus-5"), "claude-opus-5[3m]", None)],
        ),
    ] {
        let mut tl = Timeline::fold_events([
            AgentEvent::SessionStarted {
                provider_session_id: "session".into(),
                resume: ResumeCursor(json!({})),
                model: Some(requested.into()),
            },
            ev::user("user", "hello"),
        ]);
        for (model, from, reason) in transitions {
            tl.apply_at(
                None,
                &AgentEvent::ServedModel {
                    model: model.into(),
                    from: from.map(str::to_string),
                    reason: reason.map(str::to_string),
                },
            );
        }
        assert_eq!(tl.turns[0].served_model.as_deref(), Some(served));
        let changes: Vec<_> = tl
            .entries
            .iter()
            .filter_map(|e| match &e.content {
                EntryContent::ModelChanged { from, to, reason } => {
                    Some((from.as_deref(), to.as_str(), reason.as_deref()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(changes, expected, "{requested} -> {served}");
    }
}

#[test]
fn streamed_deltas_follow_background_items_and_keep_reused_replies_in_their_turns() {
    let turn = |n: u64| {
        [
            at(n * 10, ev::user(&format!("user-{n}"), "go")),
            at(n * 10 + 1, ev::turn_started(&format!("turn-{n}"))),
            at(
                n * 10 + 2,
                ev::delta(
                    "pi-assistant-0:0",
                    DeltaKind::AssistantText,
                    &format!("text {n}"),
                ),
            ),
            at(n * 10 + 3, ev::turn_done(&format!("turn-{n}"))),
        ]
    };
    let mut log = Vec::new();
    for n in 1..=2 {
        let evs = turn(n);
        log.extend_from_slice(&evs[..3]);
        if n == 1 {
            log.push(ev::started(running("background-command")).into());
            log.push(
                AgentEvent::ItemBackgrounded {
                    item_id: "background-command".into(),
                    parent_item_id: None,
                }
                .into(),
            );
        }
        log.push(
            ev::delta(
                "background-command",
                DeltaKind::CommandOutput,
                &format!("output {n}\n"),
            )
            .into(),
        );
        log.push(evs[3].clone());
    }
    log.push(
        ev::completed(item::cmd(
            "background-command",
            "ls",
            ItemStatus::Interrupted,
        ))
        .into(),
    );
    let full = Timeline::fold_events(log.iter().cloned());
    let replies: Vec<_> = full
        .entries
        .iter()
        .filter(|e| e.id == "pi-assistant-0:0")
        .map(|e| match &e.content {
            EntryContent::Item(ItemContent::AssistantMessage { text, .. }) => {
                (e.turn, text.as_str())
            }
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(replies, [(0, "text 1"), (1, "text 2")]);
    let bg: Vec<_> = full
        .entries
        .iter()
        .filter(|e| e.id == "background-command")
        .map(|e| match &e.content {
            EntryContent::Item(ItemContent::CommandExecution { output, status, .. }) => {
                (e.turn, output.as_str(), *status)
            }
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(bg, [(0, "output 1\noutput 2\n", ItemStatus::Interrupted)]);

    let log: Vec<StoredEvent> = [turn(1), turn(2)].concat();
    let full = Timeline::fold_events(log.iter().cloned());
    let suffix = Timeline::fold_events(log[4..].iter().cloned());
    let entries = |tl: &Timeline, skip: usize| -> Vec<_> {
        tl.entries[skip..]
            .iter()
            .map(|e| {
                (
                    e.id.clone(),
                    e.turn - tl.entries[skip].turn,
                    format!("{:?}", e.content),
                )
            })
            .collect()
    };
    assert_eq!(
        entries(&suffix, 0),
        entries(&full, full.entries.len() - suffix.entries.len())
    );

    let reused: Vec<StoredEvent> = [(1, "first answer"), (2, "second answer")]
        .into_iter()
        .flat_map(|(n, answer)| {
            [
                ev::user(&format!("user-{n}"), "go"),
                turn_started(),
                ev::delta(
                    "thought-1",
                    DeltaKind::ReasoningText,
                    &format!("thinking {n}"),
                ),
                ev::completed(item::reasoning("thought-1", &format!("thinking {n}"))),
                ev::delta("msg-2", DeltaKind::AssistantText, answer),
                ev::assistant("msg-2", answer),
                turn_done(),
            ]
            .into_iter()
            .enumerate()
            .map(move |(i, e)| at(n * 100 + i as u64, e))
        })
        .collect();
    let tl = Timeline::fold_events(reused);
    let rendered: Vec<_> = tl
        .entries
        .iter()
        .filter_map(|e| match &e.content {
            EntryContent::Item(
                ItemContent::AssistantMessage { text, .. } | ItemContent::Reasoning { text },
            ) => Some((
                e.turn,
                e.id.as_str(),
                text.as_str(),
                e.finished_ts.is_some(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        rendered,
        [
            (0, "thought-1", "thinking 1", true),
            (0, "msg-2", "first answer", true),
            (1, "thought-1", "thinking 2", true),
            (1, "msg-2", "second answer", true),
        ]
    );
}

#[test]
fn synthetic_entry_ids_do_not_depend_on_how_much_earlier_history_is_folded() {
    let error = |ts: u64| {
        at(
            ts,
            AgentEvent::Error {
                message: format!("boom {ts}"),
                fatal: false,
            },
        )
    };
    let log = [
        at(1, ev::user("user-1", "go")),
        error(2),
        at(3, ev::turn_end("turn-1", TurnStatus::Failed)),
        at(4, ev::user("user-2", "again")),
        error(5),
        error(5),
    ];
    let full = Timeline::fold_events(log.iter().cloned());
    let suffix = Timeline::fold_events(log[3..].iter().cloned());
    let ids = |tl: &Timeline| -> Vec<_> {
        tl.entries
            .iter()
            .filter(|e| matches!(e.content, EntryContent::Error { .. }))
            .map(|e| e.id.clone())
            .collect()
    };
    assert_eq!(ids(&full), ["error-2", "error-5", "error-5-1"]);
    assert_eq!(ids(&suffix), ["error-5", "error-5-1"]);

    let legacy = Timeline::fold_events([
        AgentEvent::Error {
            message: "old".into(),
            fatal: false,
        },
        AgentEvent::Error {
            message: "older".into(),
            fatal: false,
        },
    ]);
    assert_eq!(ids(&legacy), ["error-1", "error-2"]);
}

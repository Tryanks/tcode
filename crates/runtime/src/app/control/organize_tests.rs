use super::*;
use crate::app::test_support::*;
use agent::test_support::ev;
use control_mcp::GetThreadParams;
use tcode_core::pull_request::{self, PullRequestKey, PullRequestSource};
use tcode_core::pull_request_watch::PullRequestWatch;
use tcode_protocol::{HostMessage, TurnDue};

fn thread(id: &str, cwd: &Path) -> SessionMeta {
    let mut meta = SessionMeta::new(ProviderKind::ClaudeCode, cwd.to_path_buf(), None);
    meta.id = id.into();
    meta.title = format!("Thread {id}");
    meta.project_id = Some("p".into());
    meta
}

fn update(changes: Vec<ThreadChange>, dry_run: bool) -> ControlOp {
    ControlOp::UpdateThreads(UpdateThreadsParams {
        changes,
        dry_run: Some(dry_run),
    })
}

fn change(thread_id: &str, op: ThreadOp, expect: Option<Expect>) -> ThreadChange {
    ThreadChange {
        thread_id: thread_id.into(),
        op,
        expect,
    }
}

fn results(answer: &serde_json::Value) -> Vec<BatchResult> {
    serde_json::from_value(answer["results"].clone()).unwrap()
}

fn audited_in(view: &ClientView, id: &str, action: &str) -> bool {
    view.timeline(id).entries.iter().any(|e| {
        matches!(&e.content, EntryContent::ControlAction(m) if m.actor_thread_id == "caller" && m.action == action)
    })
}

#[test]
fn update_threads_previews_then_settles_with_its_real_side_effects() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-update-threads");
    let root = store.root().clone();
    for id in ["caller", "done", "running", "queued", "stale"] {
        stored_thread(&store, id, ProviderKind::ClaudeCode, &root.join(id), |m| {
            m.project_id = Some("p".into());
            if id == "done" {
                m.pinned_at = Some(1);
                pull_request::link_pull_request(
                    &mut m.pull_requests,
                    PullRequestKey::new("github.com", "sample/project", 7),
                    "https://github.com/sample/project/pull/7".into(),
                    PullRequestSource::Manual,
                    1,
                    true,
                );
                m.pull_requests[0].watch = Some(PullRequestWatch::new(1));
            }
        });
    }
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let done = first_turn(&state, cx, &providers, "done", 0);
    done.play([ev::turn_done("turn")]);
    cx.run_until_seen(|v| v.status("done").running_turn.is_none());
    first_turn(&state, cx, &providers, "running", 1);
    state.open(cx, "queued");
    state.cmd_ok(
        cx,
        Command::ScheduleTurn {
            session_id: "queued".into(),
            text: "Later".into(),
            attachment_paths: Vec::new(),
            due: TurnDue::AfterSecs(3600),
        },
    );
    let get = ControlOp::GetThread(GetThreadParams {
        thread_id: "done".into(),
    });
    let last_activity = state.control_op(cx, "caller", get).unwrap()["last_activity_at"]
        .as_u64()
        .unwrap();
    cx.clock.advance(Duration::from_secs(60));

    let batch = |dry_run| {
        let expect_active = Some(Expect {
            last_activity_at: Some(last_activity),
            state: Some("active".into()),
            ..Default::default()
        });
        let expect_pos = Some(Expect {
            max_position: Some(41),
            ..Default::default()
        });
        update(
            vec![
                change("done", ThreadOp::Settle, expect_active),
                change("running", ThreadOp::Settle, None),
                change("queued", ThreadOp::Settle, None),
                change("stale", ThreadOp::Settle, expect_pos),
            ],
            dry_run,
        )
    };
    let skipped = |target: &str, reason: &str| BatchResult {
        target: target.into(),
        outcome: Outcome::Skipped,
        reason: Some(reason.into()),
        side_effects: None,
    };
    let preview = results(&state.control_op(cx, "caller", batch(true)).unwrap());
    assert_eq!(preview[0].outcome, Outcome::WouldApply);
    let foretold = preview[0].side_effects.clone();
    assert!(foretold.as_ref().is_some_and(|e| !e.is_empty()));
    assert_eq!(
        preview[1..],
        [
            skipped("running", "busy"),
            skipped("queued", "busy"),
            skipped("stale", "changed_since_preview")
        ]
    );
    cx.run_until_parked();
    let shown = cx.seen().session("done").unwrap();
    assert!(
        !shown.is_settled() && shown.pinned_at.is_some() && shown.pull_requests[0].watch.is_some()
    );
    assert!(!audited_in(cx.seen(), "done", "settle"));

    let applied = results(&state.control_op(cx, "caller", batch(false)).unwrap());
    assert_eq!(
        applied,
        vec![
            BatchResult {
                target: "done".into(),
                outcome: Outcome::Applied,
                reason: None,
                side_effects: foretold
            },
            skipped("running", "busy"),
            skipped("queued", "busy"),
            skipped("stale", "changed_since_preview"),
        ]
    );
    assert!(matches!(done.next_command(cx), SessionCommand::Shutdown));
    cx.run_until_seen(|v| audited_in(v, "done", "settle"));
    let shown = cx.seen().session("done").unwrap();
    assert!(
        shown.is_settled() && shown.pinned_at.is_none() && shown.pull_requests[0].watch.is_none()
    );
    for id in ["running", "queued", "stale"] {
        assert!(!cx.seen().session(id).unwrap().is_settled(), "{id}");
    }
    assert_eq!(cx.seen().status("queued").queued_messages.len(), 1);

    let stale_expect = Some(Expect {
        state: Some("active".into()),
        ..Default::default()
    });
    let stale_state = state
        .control_op(
            cx,
            "caller",
            update(
                vec![change("done", ThreadOp::Unsettle, stale_expect)],
                false,
            ),
        )
        .unwrap();
    assert_eq!(
        results(&stale_state),
        vec![skipped("done", "changed_since_preview")]
    );
    let unsettled = state
        .control_op(
            cx,
            "caller",
            update(vec![change("done", ThreadOp::Unsettle, None)], false),
        )
        .unwrap();
    assert_eq!(results(&unsettled)[0].outcome, Outcome::Applied);
    cx.run_until_parked();
    let shown = cx.seen().session("done").unwrap();
    assert_eq!(shown.settled_override, Some(SettledOverride::Active));
    assert!(shown.pinned_at.is_none() && shown.pull_requests[0].watch.is_none());
}

#[test]
fn follow_up_carries_the_hosts_time_and_keeps_it_when_set_again() {
    let store = TestStore::new("tcode-control-follow-up-since");
    store.upsert_meta(&thread("follow", store.root())).unwrap();
    let cx = &mut TestAppContext::default();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.subscribe(cx, Topic::Index);
    let added = cx.now_secs();
    let follow_up = |note: Option<&str>| Command::SetFollowUp {
        session_id: "follow".into(),
        on: true,
        note: note.map(Into::into),
    };
    state.dispatch_command(cx, 1, follow_up(None));
    cx.run_until_parked();
    cx.clock.advance(Duration::from_secs(3600));
    state.dispatch_command(cx, 2, follow_up(Some("check the deploy")));
    cx.run_until_parked();
    assert_eq!(
        cx.seen().session("follow").unwrap().follow_up,
        Some(FollowUp {
            since: added,
            note: Some("check the deploy".into())
        })
    );
}

#[test]
fn follow_up_parked_and_the_suggest_tier_hold_automatic_settlement() {
    let store = TestStore::new("tcode-control-protections");
    let stamp = test_start_millis();
    for id in ["plain", "follow", "parked"] {
        let mut meta = thread(id, store.root());
        match id {
            "follow" => {
                meta.follow_up = Some(FollowUp {
                    since: 1,
                    note: None,
                })
            }
            "parked" => meta.parked_at = Some(1),
            _ => {}
        }
        store.upsert_meta(&meta).unwrap();
        store
            .append_event(id, stamp, &ev::turn_done("finished"))
            .unwrap();
    }
    std::fs::write(
        store.root().join("settings.json"),
        r#"{"settlement_automation":"suggest"}"#,
    )
    .unwrap();
    let cx = &mut TestAppContext::default();
    cx.clock.advance(Duration::from_secs(10 * 86_400));
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.subscribe(cx, Topic::Index);
    state.update(cx, |s, cx| s.start_activity(cx));
    cx.run_until_parked();
    let settled = |cx: &TestAppContext| {
        ["plain", "follow", "parked"].map(|id| cx.seen().session(id).unwrap().is_settled())
    };
    assert_eq!(
        settled(cx),
        [false, false, false],
        "suggest settles nothing"
    );

    state.patch(
        cx,
        SettingsPatch::SettlementAutomation(
            tcode_core::control::SettlementAutomation::ExplicitSignals,
        ),
    );
    assert_eq!(settled(cx), [true, false, false]);

    state.dispatch_command(
        cx,
        2,
        Command::SetFollowUp {
            session_id: "follow".into(),
            on: false,
            note: None,
        },
    );
    state.dispatch_command(
        cx,
        3,
        Command::SetParked {
            session_id: "parked".into(),
            parked: false,
        },
    );
    cx.run_until_parked();
    assert_eq!(settled(cx), [true, true, true]);
}

#[test]
fn unreadable_own_files_do_not_stop_the_host_and_are_never_written_over() {
    let store = TestStore::new("tcode-control-unreadable");
    std::fs::create_dir_all(store.root()).unwrap();
    let torn = "[{\"id\":";
    let log = store.root().join("control_activity.json");
    std::fs::write(&log, torn).unwrap();
    for id in ["caller", "old"] {
        store.upsert_meta(&thread(id, store.root())).unwrap();
    }
    let cx = &mut TestAppContext::default();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    for title in ["Once", "Twice"] {
        let rename = update(
            vec![change(
                "old",
                ThreadOp::Rename {
                    title: title.into(),
                },
                None,
            )],
            false,
        );
        assert_eq!(
            results(&state.control_op(cx, "caller", rename).unwrap())[0].outcome,
            Outcome::Applied
        );
    }
    let refusals = cx
        .drain_outgoing()
        .into_iter()
        .filter(|m| matches!(m, HostMessage::Event(e) if matches!(&e.event, ServerEvent::Runtime(RuntimeEvent::Error(RuntimeError::FileUnreadable { .. })))))
        .count();
    assert_eq!(refusals, 1, "said once, not at every write");
    state.update(cx, |s, _| s.close_store().unwrap());
    assert_eq!(std::fs::read_to_string(log).unwrap(), torn);
}

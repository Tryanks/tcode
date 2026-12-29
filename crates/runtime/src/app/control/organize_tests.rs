use super::*;
use crate::app::control::tests::thread_in;
use crate::app::test_support::*;
use agent::test_support::ev;
use control_mcp::GetThreadParams;
use tcode_core::pull_request::{self, PullRequestKey, PullRequestSource};
use tcode_core::pull_request_watch::PullRequestWatch;
use tcode_protocol::{HostMessage, TurnDue};

fn thread(id: &str, cwd: &Path) -> SessionMeta {
    thread_in(id, cwd, "p")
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

fn outcome(answer: &serde_json::Value) -> (u64, Vec<BatchResult>) {
    let others = match answer.get("others") {
        Some(others) => serde_json::from_value(others.clone()).unwrap(),
        None => Vec::new(),
    };
    (answer["applied"].as_u64().unwrap(), others)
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
    assert!(
        preview[0]
            .side_effects
            .as_ref()
            .is_some_and(|e| { e.iter().any(|effect| effect == "provider detached") })
    );
    assert_eq!(
        preview[1..],
        [
            skipped("running", "busy: a running turn"),
            skipped("queued", "busy: 1 queued message"),
            skipped("stale", "changed_since_preview")
        ]
    );
    cx.run_until_parked();
    let shown = cx.seen().session("done").unwrap();
    assert!(
        !shown.is_settled() && shown.pinned_at.is_some() && shown.pull_requests[0].watch.is_some()
    );
    assert!(!audited_in(cx.seen(), "done", "settle"));

    let applied = state.control_op(cx, "caller", batch(false)).unwrap();
    assert_eq!(
        outcome(&applied),
        (
            1,
            vec![
                skipped("running", "busy: a running turn"),
                skipped("queued", "busy: 1 queued message"),
                skipped("stale", "changed_since_preview"),
            ]
        )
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
        outcome(&stale_state),
        (0, vec![skipped("done", "changed_since_preview")])
    );
    let unsettled = state
        .control_op(
            cx,
            "caller",
            update(vec![change("done", ThreadOp::Unsettle, None)], false),
        )
        .unwrap();
    assert_eq!(outcome(&unsettled), (1, Vec::new()));
    cx.run_until_parked();
    let shown = cx.seen().session("done").unwrap();
    assert_eq!(shown.settled_override, Some(SettledOverride::Active));
    assert!(shown.pinned_at.is_none() && shown.pull_requests[0].watch.is_none());
}

#[test]
fn follow_up_parked_and_the_suggest_tier_hold_automatic_settlement() {
    let store = TestStore::new("tcode-control-protections");
    let stamp = test_start_millis();
    for id in ["plain", "follow", "parked"] {
        let mut meta = thread(id, store.root());
        if id == "parked" {
            meta.parked_at = Some(1);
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
    let follow_since = cx.now_secs();
    let follow_up = |note: Option<&str>| Command::SetFollowUp {
        session_id: "follow".into(),
        on: true,
        note: note.map(Into::into),
    };
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.subscribe(cx, Topic::Index);
    state.dispatch_command(cx, 1, follow_up(None));
    cx.run_until_parked();
    cx.clock.advance(Duration::from_secs(10 * 86_400));
    state.dispatch_command(cx, 2, follow_up(Some("check the deploy")));
    state.update(cx, |s, cx| s.start_activity(cx));
    cx.run_until_parked();
    assert_eq!(
        cx.seen().session("follow").unwrap().follow_up,
        Some(FollowUp {
            since: follow_since,
            note: Some("check the deploy".into())
        })
    );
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

fn working_thread(cx: &mut TestAppContext, store: &TestStore) -> (TestEntity, Played) {
    store.upsert_meta(&thread("t", store.root())).unwrap();
    let (state, providers) = controlled_host(cx, store);
    state.subscribe(cx, Topic::Index);
    let agent = first_turn(&state, cx, &providers, "t", 0);
    (state, agent)
}

fn finish(cx: &mut TestAppContext, agent: &Played, consent_quote: Option<&str>) -> String {
    let mut arguments = serde_json::json!({ "when": "end_of_turn" });
    if let Some(quote) = consent_quote {
        arguments["consent_quote"] = quote.into();
    }
    agent.control(cx, "settle_self", arguments).unwrap()["status"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn read_to_the_end(cx: &mut TestAppContext, state: &TestEntity) {
    let through = cx.seen().session("t").unwrap().updated_at;
    state.cmd_ok(
        cx,
        Command::MarkSessionRead {
            session_id: "t".into(),
            through,
        },
    );
    cx.run_until_parked();
}

fn settled(cx: &TestAppContext) -> bool {
    cx.seen().session("t").unwrap().is_settled()
}

fn finished(cx: &TestAppContext) -> Option<tcode_core::control::FinishedWork> {
    cx.seen().session("t").unwrap().finished_work()
}

#[test]
fn finished_work_settles_once_the_user_has_read_it_and_left() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-finished-work");
    let (state, agent) = working_thread(cx, &store);
    assert_eq!(finish(cx, &agent, None), "armed");
    cx.clock.advance(Duration::from_secs(5));
    agent.play([ev::turn_done("turn")]);
    cx.run_until_seen(|view| view.session("t").unwrap().finished_work().is_some());
    state.leave(cx, "t");
    cx.run_until_parked();
    assert!(!settled(cx), "left before it was read");

    state.open(cx, "t");
    read_to_the_end(cx, &state);
    assert!(!settled(cx), "still on screen");
    state.leave(cx, "t");
    cx.run_until_seen(|view| view.session("t").unwrap().is_settled());
}

#[test]
fn an_end_of_turn_settle_waits_for_that_turns_work_and_no_later_turn_inherits_it() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-settle-one-turn");
    let (state, agent) = working_thread(cx, &store);
    let background = |count| AgentEvent::BackgroundTasksChanged { count };

    assert_eq!(finish(cx, &agent, Some("settle yourself")), "armed");
    agent.play([background(1), ev::turn_done("turn")]);
    agent.fence(cx, "t");
    agent.play([
        ev::turn_started("woken"),
        background(0),
        ev::turn_done("woken"),
    ]);
    agent.fence(cx, "t");
    cx.run_until_parked();
    assert!(!settled(cx), "the next turn has work of its own");

    state.send(cx, "t", "Settle yourself");
    agent.start_turn(cx, "asked");
    cx.run_until_seen(|view| view.status("t").running_turn.is_some());
    finish(cx, &agent, Some("Settle yourself"));
    agent.play([background(1), ev::turn_done("asked")]);
    agent.fence(cx, "t");
    assert!(!settled(cx), "its own work still runs");
    agent.play([background(0)]);
    cx.run_until_seen(|view| view.session("t").unwrap().is_settled());
}

#[test]
fn a_suggested_settle_waits_for_the_user_and_dismissing_it_leaves_the_inactivity_rule() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-suggested-settle");
    let (state, agent) = working_thread(cx, &store);
    state.patch(
        cx,
        SettingsPatch::SettlementAutomation(SettlementAutomation::Suggest),
    );
    assert_eq!(finish(cx, &agent, None), "suggested");
    assert_eq!(finished(cx), None, "the turn still runs");
    agent.play([ev::turn_done("turn")]);
    cx.run_until_seen(|view| view.session("t").unwrap().finished_work().is_some());
    read_to_the_end(cx, &state);
    state.leave(cx, "t");
    state.patch(
        cx,
        SettingsPatch::SettlementAutomation(SettlementAutomation::ExplicitSignals),
    );
    cx.run_until_parked();
    assert!(!settled(cx));

    state.cmd_ok(
        cx,
        Command::DismissSettleSuggestion {
            session_id: "t".into(),
        },
    );
    cx.run_until_parked();
    assert_eq!(finished(cx), None);
    cx.clock.advance(Duration::from_secs(4 * 86_400));
    cx.run_until_seen(|view| view.session("t").unwrap().is_settled());
}

#[test]
fn the_models_own_judgment_settles_nothing_the_user_keeps_open() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-finished-kept");
    let mut project = Project::from_root(store.root().clone());
    project.id = "p".into();
    store.upsert_project(&project).unwrap();
    let (state, agent) = working_thread(cx, &store);
    let finished_call = serde_json::json!({ "when": "end_of_turn" });

    state.patch(
        cx,
        SettingsPatch::ProjectSettlement {
            project_id: "p".into(),
            value: Some(tcode_core::settings::ProjectSettlementSettings {
                auto_settle_after_days: Some(None),
                auto_settle_on_merge: None,
            }),
        },
    );
    assert_eq!(finish(cx, &agent, None), "suggested");

    let parked = |parked| Command::SetParked {
        session_id: "t".into(),
        parked,
    };
    state.cmd_ok(cx, parked(true));
    assert!(
        agent
            .control(cx, "settle_self", finished_call.clone())
            .is_err()
    );
    state.cmd_ok(cx, parked(false));
    state.patch(
        cx,
        SettingsPatch::SettlementAutomation(SettlementAutomation::Off),
    );
    assert!(agent.control(cx, "settle_self", finished_call).is_err());
    assert_eq!(finish(cx, &agent, Some("settle yourself")), "armed");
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
            outcome(&state.control_op(cx, "caller", rename).unwrap()),
            (1, Vec::new())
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

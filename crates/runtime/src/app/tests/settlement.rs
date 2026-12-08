use super::*;

#[test]
fn cold_lifecycle_migrates_legacy_settlement_and_ages_from_events_after_rename() {
    let store = TestStore::new("cold-settlement");
    let clock = test_clock();
    let stamp = clock.host_clock().unix_millis();
    clock.advance(Duration::from_secs(10 * 86_400));
    for id in ["inherit", "never"] {
        let mut p = Project::from_root(store.root().join(id));
        p.id = id.into();
        store.upsert_project(&p).unwrap();
    }
    for (id, settled) in [
        ("legacy", Some(7)),
        ("aged", None),
        ("untouched", None),
        ("never", None),
    ] {
        let proj = if id == "never" { "never" } else { "inherit" };
        let meta: SessionMeta = serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "provider": "codex", "cwd": store.root(),
            "created_at": stamp / 1000, "updated_at": stamp / 1000, "settled_at": settled, "project_id": proj,
        })).unwrap();
        store.upsert_meta(&meta).unwrap();
    }
    for id in ["aged", "never"] {
        store
            .append_event(id, stamp, &ev::user("old-human", "An old request"))
            .unwrap();
    }
    std::fs::write(store.root().join("settings.json"), r#"{"auto_settle_after_days":null,"project_settlement_overrides":{"inherit":{},"never":{"auto_settle_after_days":null}}}"#).unwrap();

    let host = crate::pipe::tests::PipeHost::from_store((*store).clone(), Some(clock.host_clock()));
    host.link
        .command_blocking(Command::RenameSession {
            session_id: "aged".into(),
            title: "Recently renamed".into(),
        })
        .unwrap();
    for patch in [
        SettingsPatch::AutoSettleAfterDays(Some(0.5)),
        SettingsPatch::ProjectSettlement {
            project_id: "never".into(),
            value: Some(tcode_core::settings::ProjectSettlementSettings {
                auto_settle_after_days: Some(Some(91.0)),
                ..Default::default()
            }),
        },
    ] {
        assert_eq!(
            host.link
                .command_blocking(Command::PatchSettings { patch })
                .unwrap_err()
                .code,
            "invalid_settings"
        );
    }
    host.link
        .command_blocking(Command::PatchSettings {
            patch: SettingsPatch::AutoSettleAfterDays(Some(3.0)),
        })
        .unwrap();
    host.wait_settled("aged", stamp / 1000);
    host.shutdown();

    let restarted = crate::pipe::tests::PipeHost::from_store(
        SessionStore::open_at(store.root().clone()).unwrap(),
        Some(clock.host_clock()),
    );
    let snapshot = restarted.next_snapshot();
    let settled = restarted.settled_threads();
    let find = |id: &str| {
        snapshot
            .sessions
            .iter()
            .chain(&settled.sessions)
            .find(|m| m.id == id)
            .unwrap()
    };
    assert_eq!(
        find("legacy").settled_override,
        Some(tcode_core::project::SettledOverride::Settled)
    );
    assert_eq!(find("legacy").settled_at, Some(7));
    assert!(
        find("aged").is_settled() && !find("never").is_settled() && !find("untouched").is_settled()
    );

    let inherited: Command = serde_json::from_str(r#"{"type":"patch_settings","content":{"patch":{"type":"project_settlement","content":{"project_id":"never","value":{}}}}}"#).unwrap();
    restarted.link.command_blocking(inherited).unwrap();
    restarted.wait_settled("never", stamp / 1000);
    restarted.shutdown();
}

#[test]
fn the_index_leaves_settled_threads_to_pages_and_families() {
    use tcode_protocol::{SettledCursor, SettledScope};
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("index-settled-pages");
    for (id, settled, parent) in [
        ("active", None, None),
        ("active-child", Some(5), Some("active")),
        ("old", Some(10), None),
        ("old-child", None, Some("old")),
        ("older", Some(5), None),
        ("newest", Some(20), None),
    ] {
        stored_thread(&store, id, ProviderKind::Codex, store.root(), |m| {
            m.project_id = Some("project".into());
            m.settled_at = settled;
            m.settled_override = settled.map(|_| tcode_core::project::SettledOverride::Settled);
            m.parent_session_id = parent.map(str::to_owned);
        });
    }
    let (state, _) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let ids = |sessions: &[SessionMeta]| -> Vec<String> {
        sessions.iter().map(|m| m.id.clone()).collect()
    };
    let snapshot = cx
        .drain_outgoing()
        .into_iter()
        .find_map(|m| match m {
            HostMessage::Event(EventEnvelope {
                event: ServerEvent::IndexSnapshot(s),
                ..
            }) => Some(s),
            _ => None,
        })
        .unwrap();
    let mut listed = ids(&snapshot.sessions);
    listed.sort();
    assert_eq!(listed, ["active", "active-child"]);
    let mut active: Vec<_> = snapshot.summary.activity.keys().cloned().collect();
    active.sort();
    assert_eq!(active, listed);
    assert_eq!(snapshot.summary.settled_counts["project"], 3);

    let page = |cx: &mut TestAppContext, before: Option<SettledCursor>| {
        extract!(
            state
                .query(
                    cx,
                    tcode_protocol::Query::SettledSessions {
                        scope: SettledScope::default(),
                        before,
                        limit: 2,
                    },
                )
                .unwrap(),
            QueryResponse::SettledSessions(p) => p
        )
    };
    let first = page(cx, None);
    assert_eq!(ids(&first.sessions), ["newest", "old"]);
    assert!(first.activity.contains_key("old"));
    let rest = page(
        cx,
        Some(SettledCursor {
            at: 10,
            id: "old".into(),
        }),
    );
    assert_eq!(ids(&rest.sessions), ["older"]);
    let family = extract!(
        state
            .query(
                cx,
                tcode_protocol::Query::ThreadFamily {
                    session_id: "old-child".into(),
                },
            )
            .unwrap(),
        QueryResponse::ThreadFamily(family) => family
    );
    assert_eq!(ids(&family.sessions), ["old", "old-child"]);
}

#[test]
fn first_index_snapshot_includes_persisted_child_runs_and_human_resume_status() {
    use tcode_core::pull_request::{
        Mergeability, PullRequestKey, PullRequestSnapshot, PullRequestSource, PullRequestState,
        link_pull_request,
    };
    use tcode_services::store::Mutation;

    let store = TestStore::new("startup-human-clock");
    let hour = 3_600_000;
    let clock = test_clock();
    let created = clock.host_clock().unix_millis();
    clock.advance(Duration::from_secs(10 * 3_600));
    let (merged, resumed, completed) = (created + 2 * hour, created + 4 * hour, created + 5 * hour);
    let mut meta = SessionMeta::new(ProviderKind::Codex, store.root().clone(), None);
    meta.id = "resumed".into();
    meta.created_at = created / 1000;
    link_pull_request(
        &mut meta.pull_requests,
        PullRequestKey::new("github.com", "sample/project", 1),
        "https://github.com/sample/project/pull/1".into(),
        PullRequestSource::Agent,
        created / 1000,
        true,
    );
    let merged_at = chrono::DateTime::from_timestamp_millis(merged as i64)
        .unwrap()
        .to_rfc3339();
    meta.pull_requests[0].snapshot = Some(PullRequestSnapshot {
        state: PullRequestState::Merged,
        title: "Sample change".into(),
        head_branch: "sample-change".into(),
        base_branch: "main".into(),
        is_draft: false,
        updated_at: Some(merged_at.clone()),
        synced_at: merged / 1000,
        closed_at: Some(merged_at.clone()),
        merged_at: Some(merged_at),
        author: None,
        additions: Some(1),
        deletions: Some(1),
        changed_files: Some(1),
        review_decision: None,
        checks_state: None,
        mergeability: Mergeability::Unknown,
    });
    store.upsert_meta(&meta).unwrap();
    for (id, parent) in [("lead", None), ("worker", Some("lead"))] {
        stored_thread(&store, id, ProviderKind::Codex, store.root(), |m| {
            m.parent_session_id = parent.map(str::to_owned);
            m.created_at = created / 1000;
        });
    }
    let mut log = vec![
        (resumed, ev::user("resume", "One more change")),
        (resumed + 1, ev::turn_started("resumed-run")),
    ];
    log.extend((0..300).map(|s| {
        (
            resumed + 2 + s,
            persisted_assistant_event(&format!("step {s}")),
        )
    }));
    log.push((completed, completed_turn("resumed-run")));
    for (id, sender) in [
        ("resumed", MessageOrigin::Human),
        ("worker", MessageOrigin::Agent),
    ] {
        let ms: Vec<_> = log
            .iter()
            .map(|(ts, e)| {
                let origin = matches!(
                    e,
                    AgentEvent::ItemCompleted(ThreadItem {
                        content: ItemContent::UserMessage { .. },
                        ..
                    })
                )
                .then_some(sender);
                Mutation::append_authored_event(id, *ts, e, None, origin, |_| None).unwrap()
            })
            .collect();
        store.apply(&ms).unwrap();
    }

    let host = crate::pipe::tests::PipeHost::from_store((*store).clone(), Some(clock.host_clock()));
    let snapshot = host.next_snapshot();
    assert_eq!(snapshot.summary.activity.len(), 3);
    assert!(
        !snapshot
            .sessions
            .iter()
            .find(|m| m.id == "resumed")
            .unwrap()
            .is_settled()
    );
    assert!(children_hold(&snapshot.summary.activity["lead"]));
    let worker = snapshot.summary.activity["worker"].agent.unwrap();
    assert_eq!(
        (worker.run_started_at, worker.run_completed_at),
        (Some(resumed + 1), Some(completed))
    );
    assert_eq!(
        worker.execution,
        tcode_core::settlement::AgentExecution::Finished
    );
    host.shutdown();
}

#[test]
fn archiving_in_flight_forking_unforkable_and_unwritable_relaunch_are_refused() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("refused-operations");
    stored_thread(
        &store,
        "busy",
        ProviderKind::Codex,
        &store.root().join("thread"),
        |_| {},
    );
    stored_thread(&store, "empty", ProviderKind::Codex, store.root(), |_| {});
    std::fs::create_dir_all(store.root().join("relaunch.json")).unwrap();
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    first_turn(&state, cx, &providers, "busy", 0);
    assert_eq!(
        state.cmd_err_code(
            cx,
            Command::ArchiveSession {
                session_id: "busy".into()
            }
        ),
        "thread_busy"
    );
    assert_eq!(cx.seen().session("busy").unwrap().archived_at, None);
    for (cmd, code) in [
        (
            Command::ForkThread {
                id: "empty".into(),
                at: None,
            },
            "fork_unavailable",
        ),
        (
            Command::WriteRelaunchMarker {
                session_id: None,
                reopen_settings: "computer_use".into(),
            },
            "relaunch_marker",
        ),
    ] {
        assert_eq!(state.cmd_err_code(cx, cmd), code);
    }
}

#[test]
fn manual_settlement_is_thread_local_and_waits_for_the_queue_and_the_user() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("manual-settlement");
    stored_thread(
        &store,
        "parent",
        ProviderKind::Codex,
        &store.root().join("parent"),
        |m| {
            m.unsettled_at = Some(1);
        },
    );
    stored_thread(
        &store,
        "child",
        ProviderKind::Codex,
        &store.root().join("child"),
        |m| {
            m.parent_session_id = Some("parent".into());
            m.expectation = Some(ChildExpectation::opened(1));
        },
    );
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let settle_cmd = || Command::SettleSession {
        session_id: "parent".into(),
    };
    first_turn(&state, cx, &providers, "child", 0);
    state.leave(cx, "child");
    let parent = first_turn(&state, cx, &providers, "parent", 1);
    parent.play([completed_turn("turn")]);
    parent.fence(cx, "parent");

    state.cmd_ok(
        cx,
        Command::ScheduleTurn {
            session_id: "parent".into(),
            text: "human later".into(),
            attachment_paths: vec![],
            due: tcode_protocol::TurnDue::AfterSecs(3600),
        },
    );
    assert_eq!(state.cmd_err_code(cx, settle_cmd()), "thread_busy");
    let human = cx.seen().status("parent").queued_messages[0].id;
    state.cmd_ok(
        cx,
        Command::DropQueued {
            session_id: "parent".into(),
            id: human,
        },
    );
    for (req, res) in [
        (
            ev::approval("approval", "shell", &[]),
            AgentEvent::ApprovalResolved {
                request_id: "approval".into(),
                decision: agent::ApprovalDecision::Option("reject".into()),
            },
        ),
        (
            AgentEvent::UserInputRequested {
                request_id: "blocking".into(),
                parent_item_id: None,
                questions: vec![],
                delivery: agent::UserInputDelivery::Blocking,
            },
            AgentEvent::UserInputResolved {
                request_id: "blocking".into(),
                answers: Default::default(),
            },
        ),
    ] {
        parent.play([req]);
        parent.fence(cx, "parent");
        assert_eq!(state.cmd_err_code(cx, settle_cmd()), "thread_busy");
        parent.play([res]);
        parent.fence(cx, "parent");
    }
    parent.play([AgentEvent::UsageLimitReached {
        resets_at: cx.now_secs() + 3_600,
    }]);
    parent.fence(cx, "parent");
    let resume = cx.seen().status("parent").queued_messages[0].clone();
    assert_eq!(resume.text, tcode_core::session::RESUME_PROMPT);
    let activity = cx.seen().activity("parent").unwrap();
    assert!(activity.settle_blocked && activity.wakes.scheduled_at.is_some());
    assert_eq!(state.cmd_err_code(cx, settle_cmd()), "thread_busy");
    state.cmd_ok(
        cx,
        Command::DropQueued {
            session_id: "parent".into(),
            id: resume.id,
        },
    );
    parent.play([AgentEvent::UserInputRequested {
        request_id: "asynchronous".into(),
        parent_item_id: None,
        questions: vec![],
        delivery: agent::UserInputDelivery::Async,
    }]);
    parent.fence(cx, "parent");
    state.cmd_ok(cx, settle_cmd());
    assert!(matches!(parent.next_command(cx), SessionCommand::Shutdown));
    let settled = |cx: &TestAppContext, id: &str| cx.seen().session(id).unwrap().is_settled();
    assert!(settled(cx, "parent") && cx.seen().session("parent").unwrap().unsettled_at.is_none());
    assert!(cx.seen().activity("child").unwrap().turn_running && !settled(cx, "child"));

    state.leave(cx, "parent");
    state.subscribe(
        cx,
        Topic::SessionEvents {
            session_id: "parent".into(),
        },
    );
    assert!(settled(cx, "parent"));
    for cmd in [
        Command::ArchiveSession {
            session_id: "parent".into(),
        },
        Command::UnarchiveSession {
            session_id: "parent".into(),
        },
    ] {
        state.cmd_ok(cx, cmd);
    }
    cx.run_until_seen(|v| v.session("parent").is_some());
    assert!(settled(cx, "parent"));
    state.open(cx, "parent");
    assert!(settled(cx, "parent"));

    state.cmd_ok(
        cx,
        Command::UnsettleSession {
            session_id: "parent".into(),
        },
    );
    assert_eq!(
        cx.seen().session("parent").unwrap().settled_override,
        Some(tcode_core::project::SettledOverride::Active)
    );
    state.send(cx, "parent", "new work");
    let next = providers.started(cx, 2);
    let (delivery_id, text) = next.next_turn(cx);
    assert_eq!(text, "new work");
    next.play([AgentEvent::TurnAccepted { delivery_id }]);
    cx.run_until_seen(|v| v.session("parent").unwrap().settled_override.is_none());
    let meta = cx.seen().session("parent").unwrap();
    assert!(!meta.is_settled() && meta.unsettled_at.is_some());
    state.cmd_ok(cx, Command::ShutdownAllAndFlush);
    assert!(
        !AppState::new((*store).clone())
            .unwrap()
            .find_meta("parent")
            .unwrap()
            .is_settled()
    );
}

#[test]
fn a_report_reopens_only_its_lead_and_never_reaches_an_archived_or_deleted_one() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("completion-admission");
    let cases = [
        "valid",
        "renamed",
        "archived_child",
        "archived_parent",
        "deleted_parent",
    ];
    for case in cases {
        let (ancestor, parent, child) = (
            format!("{case}-ancestor"),
            format!("{case}-parent"),
            format!("{case}-child"),
        );
        stored_thread(
            &store,
            &ancestor,
            ProviderKind::Codex,
            &store.root().join(&ancestor),
            |m| {
                m.settled_at = Some(1);
            },
        );
        stored_thread(
            &store,
            &parent,
            ProviderKind::Codex,
            &store.root().join(&parent),
            |m| {
                m.parent_session_id = Some(ancestor.clone());
                m.settled_at = Some(1);
            },
        );
        stored_thread(
            &store,
            &child,
            ProviderKind::Codex,
            &store.root().join(&child),
            |m| {
                m.parent_session_id = Some(parent.clone());
                m.expectation = Some(ChildExpectation::opened(1));
            },
        );
    }
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let mut launches = 0;
    for case in cases {
        let (ancestor, parent, child) = (
            format!("{case}-ancestor"),
            format!("{case}-parent"),
            format!("{case}-child"),
        );
        let cmd = match case {
            "renamed" => Some(Command::RenameSession {
                session_id: child.clone(),
                title: "Renamed".into(),
            }),
            "archived_child" => Some(Command::ArchiveSession {
                session_id: child.clone(),
            }),
            "archived_parent" => Some(Command::ArchiveSession {
                session_id: parent.clone(),
            }),
            "deleted_parent" => Some(Command::DeleteSession {
                session_id: parent.clone(),
                remove_worktree: false,
            }),
            _ => None,
        };
        if let Some(cmd) = cmd {
            state.cmd_ok(cx, cmd);
        }
        if cx.seen().session(&child).is_some() {
            let played = first_turn(&state, cx, &providers, &child, launches);
            launches += 1;
            played.play([
                report_result_event("rep", "completion evidence"),
                completed_turn("turn"),
            ]);
            played.fence(cx, &child);
        }
        if case == "valid" || case == "renamed" {
            let woken = providers.started(cx, launches);
            launches += 1;
            assert_eq!(woken.options.cwd, store.root().join(&parent));
            assert!(woken.next_turn(cx).1.contains("completion evidence"));
            assert!(!cx.seen().session(&parent).unwrap().is_settled());
        } else {
            cx.run_until_parked();
            if let Some(p) = cx.seen().session(&parent) {
                assert!(p.is_settled(), "{case}");
            }
            assert_eq!(providers.count(), launches, "{case}");
        }
        assert!(cx.seen().session(&ancestor).unwrap().is_settled(), "{case}");
    }
}

#[test]
fn manual_settle_waits_for_the_harness_background_work() {
    let cx = &mut TestAppContext::default();
    let (_store, state, _providers, provider) = played_thread(
        cx,
        "settle-background-work",
        "shell",
        ProviderKind::ClaudeCode,
    );
    state.subscribe(cx, Topic::Index);
    provider.play([
        AgentEvent::BackgroundTasksChanged { count: 1 },
        completed_turn("turn"),
    ]);
    provider.fence(cx, "shell");
    let activity = cx.seen().activity("shell").unwrap();
    assert!(!activity.working && activity.settle_blocked);
    let settle = || Command::SettleSession {
        session_id: "shell".into(),
    };
    assert_eq!(state.cmd_err_code(cx, settle()), "thread_busy");
    assert!(
        !cx.seen().session("shell").unwrap().is_settled()
            && next_command(&provider.commands).is_err()
    );

    provider.play([AgentEvent::BackgroundTasksChanged { count: 0 }]);
    provider.fence(cx, "shell");
    state.cmd_ok(cx, settle());
    cx.run_until_seen(|v| v.session("shell").unwrap().is_settled());
}

#[test]
fn a_finished_child_holds_its_lead_until_settled_and_cancel_never_delivers() {
    use tcode_core::settlement::{AgentDelivery, AgentExecution, AgentReport};
    use tcode_protocol::AgentStatus;

    let cx = &mut TestAppContext::default();
    let store = TestStore::new("agent-delivery");
    let stamp = cx.now_millis();
    cx.clock.advance(Duration::from_secs(10 * 86_400));
    let gone = std::env::temp_dir().join(format!("tcode-removed-{}", uuid::Uuid::new_v4()));
    for (id, parent) in [
        ("lead", None),
        ("worker", Some("lead")),
        ("quitter", Some("lead")),
    ] {
        stored_thread(&store, id, ProviderKind::Codex, &gone, |m| {
            m.parent_session_id = parent.map(str::to_owned);
            m.created_at = stamp / 1000;
        });
        for e in [
            ev::turn_started("run"),
            persisted_assistant_event("report"),
            completed_turn("run"),
        ] {
            store.append_event(id, stamp, &e).unwrap();
        }
    }
    let _ = std::fs::remove_dir_all(&gone);
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let activity =
        |s: &TestEntity, id: &str| s.read(|s| s.index_snapshot().summary.activity[id].clone());
    let applied = |ans: Result<serde_json::Value, String>| {
        assert_eq!(ans.unwrap()["results"][0]["outcome"], "applied")
    };
    let agent = |execution, delivery| {
        Some(AgentStatus {
            execution,
            delivery,
            report: AgentReport::None,
            run_started_at: Some(stamp),
            run_completed_at: Some(stamp),
        })
    };

    state.update(cx, |s, _| s.settings.auto_settle_after_days = None);
    state.patch(cx, SettingsPatch::AutoSettleAfterDays(Some(3.0)));
    cx.run_until(|s| {
        ["lead", "worker", "quitter"]
            .iter()
            .all(|id| s.thread_activity.contains_key(*id))
    });
    state.read(|s| {
        for id in ["lead", "worker", "quitter"] {
            assert!(!s.find_meta(id).unwrap().is_settled());
        }
    });
    assert!(children_hold(&activity(&state, "lead")));
    assert_eq!(
        activity(&state, "worker").agent,
        agent(AgentExecution::Finished, AgentDelivery::AwaitingSettle)
    );
    assert_eq!(activity(&state, "lead").agent, None);

    applied(state.control_op(
        cx,
        "lead",
        control_mcp::ControlOp::ControlThread(control_mcp::ControlThreadParams {
            changes: vec![control_mcp::RunChange {
                thread_id: "quitter".into(),
                op: control_mcp::RunOp::Cancel,
            }],
            request_id: None,
        }),
    ));
    state.read(|s| assert!(!s.find_meta("quitter").unwrap().is_settled()));
    assert_eq!(
        activity(&state, "quitter").agent,
        agent(AgentExecution::Cancelled, AgentDelivery::NotDelivered)
    );
    assert!(children_hold(&activity(&state, "lead")));
    let mut delivery = |id: &str| {
        state
            .control_op(
                cx,
                "lead",
                control_mcp::ControlOp::GetThread(control_mcp::GetThreadParams {
                    thread_id: id.into(),
                }),
            )
            .unwrap()["activity"]["agent"]["delivery"]
            .clone()
    };
    assert_eq!(
        (delivery("worker"), delivery("quitter")),
        (
            serde_json::json!("awaiting_settle"),
            serde_json::json!("not_delivered")
        )
    );

    applied(state.control_op(
        cx,
        "lead",
        control_mcp::ControlOp::UpdateThreads(control_mcp::UpdateThreadsParams {
            changes: vec![control_mcp::ThreadChange {
                thread_id: "worker".into(),
                op: control_mcp::ThreadOp::Settle,
                expect: None,
            }],
            dry_run: None,
        }),
    ));
    assert_eq!(
        activity(&state, "worker").agent,
        agent(AgentExecution::Finished, AgentDelivery::Settled)
    );
    assert!(!children_hold(&activity(&state, "lead")));
    state.patch(cx, SettingsPatch::AutoSettleAfterDays(Some(2.0)));
    cx.run_until(|s| {
        s.find_meta("lead")
            .is_some_and(|m| m.settled_at == Some(stamp / 1000))
    });

    applied(state.control_op(
        cx,
        "lead",
        control_mcp::ControlOp::SendMessage(control_mcp::SendMessageParams {
            thread_ids: vec!["worker".into()],
            text: "One more check".into(),
            mode: control_mcp::SendMode::Queue,
            attachments: None,
            request_id: None,
        }),
    ));
    state.read(|s| assert!(!s.find_meta("worker").unwrap().is_settled()));
    assert_ne!(
        activity(&state, "worker").agent.unwrap().delivery,
        AgentDelivery::Settled
    );
}

#[test]
fn an_agent_archived_before_settle_stays_not_delivered_when_restored() {
    use tcode_core::settlement::{AgentDelivery, AgentExecution};

    let cx = &mut TestAppContext::default();
    let store = TestStore::new("agent-archived-before-settle");
    let stamp = cx.now_millis();
    cx.clock.advance(Duration::from_secs(60));
    seed_family(
        &store,
        &[("lead", None), ("worker", Some("lead"))],
        stamp,
        &[
            ev::turn_started("run"),
            persisted_assistant_event("report"),
            completed_turn("run"),
        ],
    );
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let activity = |s: &TestEntity| s.read(|s| s.index_snapshot().summary.activity);
    assert!(children_hold(&activity(&state)["lead"]));
    state.cmd_ok(
        cx,
        Command::ArchiveSession {
            session_id: "worker".into(),
        },
    );
    assert!(!children_hold(&activity(&state)["lead"]));
    state.cmd_ok(
        cx,
        Command::UnarchiveSession {
            session_id: "worker".into(),
        },
    );
    let act = activity(&state);
    let w = act["worker"].agent.unwrap();
    assert_eq!(
        (w.execution, w.delivery),
        (AgentExecution::Cancelled, AgentDelivery::NotDelivered)
    );
    assert!(!children_hold(&act["lead"]));
}

#[test]
fn settling_detaches_only_its_own_provider_and_releases_its_parent() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("settlement-own-provider");
    let stamp = cx.now_millis();
    cx.clock.advance(Duration::from_secs(10 * 86_400));
    stored_thread(
        &store,
        "lead",
        ProviderKind::Codex,
        &store.root().join("lead"),
        |m| {
            m.created_at = stamp / 1000;
        },
    );
    store
        .append_event("lead", stamp, &ev::user("old-request", "Earlier work"))
        .unwrap();
    for (id, parent) in [("worker", "lead"), ("independent", "worker")] {
        stored_thread(
            &store,
            id,
            ProviderKind::Codex,
            &store.root().join(id),
            |m| {
                m.parent_session_id = Some(parent.into());
            },
        );
    }
    store.save_settings(&Settings {
        auto_settle_after_days: None,
        ..Default::default()
    });
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let spawn = |owner: &str| {
        ev::started(item::subagent(
            &format!("spawn-{owner}"),
            None,
            "explorer",
            "Inspect sample",
            ItemStatus::InProgress,
        ))
    };
    let independent = first_turn(&state, cx, &providers, "independent", 0);
    independent.play([spawn("independent")]);
    independent.fence(cx, "independent");
    state.leave(cx, "independent");
    let worker = first_turn(&state, cx, &providers, "worker", 1);
    worker.play([spawn("worker"), completed_turn("turn")]);
    worker.fence(cx, "worker");

    state.patch(cx, SettingsPatch::AutoSettleAfterDays(Some(3.0)));
    assert!(!cx.seen().session("lead").unwrap().is_settled());
    state.cmd_ok(
        cx,
        Command::SettleSession {
            session_id: "worker".into(),
        },
    );
    assert!(matches!(worker.next_command(cx), SessionCommand::Shutdown));
    let mirror = |s: &str| cx.seen().mirror(s).unwrap().id.clone();
    let (wm, im) = (mirror("spawn-worker"), mirror("spawn-independent"));
    state.open(cx, &wm);
    assert_eq!(
        cx.seen().timeline(&wm).last_turn_status,
        Some(TurnStatus::Interrupted)
    );
    assert!(
        cx.seen().activity(&im).unwrap().turn_running
            && cx.seen().activity("independent").unwrap().turn_running
    );
    assert!(next_command(&independent.commands).is_err());

    state.patch(cx, SettingsPatch::AutoSettleAfterDays(Some(2.0)));
    cx.run_until_seen(|v| v.session("lead").unwrap().settled_at == Some(stamp / 1000));
}

#[test]
fn pinning_promotes_and_exempts_until_a_settle_unpins() {
    use tcode_core::project::SettledOverride;
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("pinned-threads");
    let stamp = cx.now_millis();
    cx.clock.advance(Duration::from_secs(10 * 86_400));
    for (id, settled) in [("parked", true), ("idle", false), ("arranged", false)] {
        stored_thread(&store, id, ProviderKind::Codex, store.root(), |m| {
            m.created_at = stamp / 1000;
            m.updated_at = stamp / 1000;
            m.settled_at = settled.then_some(stamp / 1000);
            m.settled_override = settled.then_some(SettledOverride::Settled);
        });
        store
            .append_event(id, stamp, &ev::user("old-request", "Earlier work"))
            .unwrap();
    }
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.update(cx, |s, _| s.settings.auto_settle_after_days = None);

    state.cmd_ok(
        cx,
        Command::PinSession {
            session_id: "parked".into(),
            order_key: Some("n".into()),
        },
    );
    state.read(|s| {
        let p = s.find_meta("parked").unwrap();
        assert!(
            !p.is_settled()
                && p.settled_override == Some(SettledOverride::Active)
                && p.unsettled_at.is_none()
                && p.pin_order.as_deref() == Some("n")
        );
    });
    state.cmd_ok(
        cx,
        Command::PinSession {
            session_id: "idle".into(),
            order_key: None,
        },
    );
    assert_eq!(
        state.cmd_err_code(
            cx,
            Command::ReorderPinned {
                session_id: "arranged".into(),
                order_key: "m".into()
            }
        ),
        "not_pinned"
    );
    state.cmd_ok(
        cx,
        Command::ReorderPinned {
            session_id: "idle".into(),
            order_key: "p".into(),
        },
    );
    assert_eq!(
        state.read(|s| s.find_meta("idle").unwrap().updated_at),
        stamp / 1000
    );

    state.patch(cx, SettingsPatch::AutoSettleAfterDays(Some(3.0)));
    cx.run_until(|s| s.find_meta("arranged").is_some_and(|m| m.is_settled()));
    assert!(!state.read(|s| s.find_meta("idle").unwrap().is_settled()));

    state.cmd_ok(
        cx,
        Command::UnpinSession {
            session_id: "parked".into(),
        },
    );
    state.read(|s| {
        let p = s.find_meta("parked").unwrap();
        assert_eq!(
            (p.pinned_at, &p.pin_order, p.settled_override, p.updated_at),
            (None, &None, Some(SettledOverride::Active), stamp / 1000)
        );
    });
    state.cmd_ok(
        cx,
        Command::SettleSession {
            session_id: "idle".into(),
        },
    );
    state.read(|s| {
        let i = s.find_meta("idle").unwrap();
        assert!(i.is_settled() && i.pinned_at.is_none());
        for id in ["idle", "arranged"] {
            assert_eq!(s.find_meta(id).unwrap().updated_at, stamp / 1000);
        }
    });
    state.cmd_ok(
        cx,
        Command::UnsettleSession {
            session_id: "idle".into(),
        },
    );
    state.cmd_ok(
        cx,
        Command::SetAutoSettle {
            session_id: "idle".into(),
            enabled: false,
        },
    );
    state.read(|s| {
        let i = s.find_meta("idle").unwrap();
        assert!(
            !i.is_settled() && i.auto_settle_disabled_at.is_some() && i.updated_at == stamp / 1000
        );
    });
}

#[test]
fn an_old_profiles_activity_backfills_and_updates_the_index() {
    let store = TestStore::new("activity-backfill");
    std::fs::create_dir_all(store.root()).unwrap();
    let metas: Vec<_> = (0..17)
        .map(|i| {
            let mut m = SessionMeta::new(ProviderKind::Codex, store.root().clone(), None);
            m.id = format!("old-{i}");
            m
        })
        .collect();
    std::fs::write(
        store.root().join("sessions.json"),
        serde_json::to_vec(&serde_json::json!({"projects":[],"sessions":metas})).unwrap(),
    )
    .unwrap();
    for m in &metas {
        std::fs::write(store.root().join(format!("{}.jsonl", m.id)), "{\"ts\":100,\"event\":{\"type\":\"provider_start_failed\",\"error\":\"cannot start\"}}\n").unwrap();
    }
    store
        .migrate(|_| {}, &std::sync::atomic::AtomicBool::new(false))
        .unwrap();
    let host = crate::pipe::tests::PipeHost::from_store((*store).clone(), None);
    let mut activity = HashMap::new();
    loop {
        match host
            .events
            .recv_blocking()
            .expect("host event stream")
            .event
        {
            ServerEvent::IndexSnapshot(s) => activity = s.summary.activity,
            ServerEvent::IndexSummaryReplaced(s) => activity.extend(s.activity),
            ServerEvent::IndexActivitiesChanged { upserts, removed } => {
                activity.extend(upserts);
                for id in removed {
                    activity.remove(&id);
                }
            }
            _ => continue,
        }
        let mut all = activity.clone();
        all.extend(host.settled_threads().activity);
        if all.len() == metas.len() && all.values().all(|a| a.failed) {
            break;
        }
    }
    host.shutdown();

    let restarted = crate::pipe::tests::PipeHost::from_store(
        SessionStore::open_at(store.root().clone()).unwrap(),
        None,
    );
    let mut activity = restarted.next_snapshot().summary.activity;
    activity.extend(restarted.settled_threads().activity);
    assert_eq!(activity.len(), metas.len());
    assert!(activity.values().all(|a| a.failed));
    restarted.shutdown();
}

#[test]
fn deleting_the_last_child_releases_its_leads_automatic_settlement() {
    let store = TestStore::new("deleted-child-settlement");
    let clock = test_clock();
    let stamp = clock.host_clock().unix_millis();
    clock.advance(Duration::from_secs(10 * 86_400));
    seed_family(
        &store,
        &[("lead", None), ("worker", Some("lead"))],
        stamp,
        &[completed_turn("finished")],
    );
    let host = crate::pipe::tests::PipeHost::from_store((*store).clone(), Some(clock.host_clock()));
    let snapshot = host.next_snapshot();
    assert!(children_hold(&snapshot.summary.activity["lead"]));
    assert!(
        !snapshot
            .sessions
            .iter()
            .find(|m| m.id == "lead")
            .unwrap()
            .is_settled()
    );
    host.link
        .command_blocking(Command::DeleteSession {
            session_id: "worker".into(),
            remove_worktree: false,
        })
        .unwrap();
    host.wait_settled("lead", stamp / 1000);
    host.shutdown();
}

#[test]
fn settle_all_children_delivers_finished_results_and_skips_running_children() {
    use tcode_core::settlement::AgentDelivery;
    use tcode_protocol::{ChildSettlement, CommandResponse, SettleChildrenResult};
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("settle-all-children");
    for (id, parent, native) in [
        ("lead", None, false),
        ("first", Some("lead"), false),
        ("second", Some("lead"), false),
        ("running", Some("lead"), false),
        ("other", Some("another-lead"), false),
        ("native", Some("lead"), true),
    ] {
        stored_thread(
            &store,
            id,
            ProviderKind::Codex,
            &store.root().join(id),
            |m| {
                m.parent_session_id = parent.map(str::to_owned);
                m.native_subagent = native.then(|| "native-item".into());
            },
        );
    }
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    first_turn(&state, cx, &providers, "running", 0);
    state.leave(cx, "running");
    let mut result = extract!(
        state.cmd_ok(
            cx,
            Command::SettleChildren {
                session_id: "lead".into(),
            },
        ),
        CommandResponse::ChildrenSettled(result) => result
    );
    let entry = |id: &str, delivery| ChildSettlement {
        thread_id: id.into(),
        delivery,
    };
    result.settled.sort_by(|a, b| a.thread_id.cmp(&b.thread_id));
    assert_eq!(
        result,
        SettleChildrenResult {
            settled: vec![
                entry("first", AgentDelivery::Settled),
                entry("second", AgentDelivery::Settled)
            ],
            skipped: vec![entry("running", AgentDelivery::Running)],
        }
    );
    for id in ["first", "second"] {
        assert!(cx.seen().session(id).unwrap().is_settled());
        assert_eq!(
            cx.seen().activity(id).unwrap().agent.unwrap().delivery,
            AgentDelivery::Settled
        );
    }
    for id in ["lead", "running", "other", "native"] {
        assert!(!cx.seen().session(id).unwrap().is_settled(), "{id}");
    }
}

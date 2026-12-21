use super::*;

#[test]
fn report_callbacks_carry_the_report_verbatim_and_label_fallbacks() {
    use tcode_core::notice::{
        CallbackEvent, HostNotice, ORCHESTRATE_FALLBACK_LABEL, ORCHESTRATE_REPORT_LABEL,
        OrchestrateCallback, host_notice,
    };
    fn only_callback(text: &str) -> OrchestrateCallback {
        let Some(HostNotice::Orchestrate(mut cbs)) = host_notice(text) else {
            panic!("not a callback: {text}")
        };
        assert_eq!(cbs.len(), 1);
        cbs.remove(0)
    }

    let report = "界".repeat(5000);
    let text = assemble_report_callback(
        "child",
        "Title",
        "reported",
        CallbackBody::Report(&report),
        None,
    );
    assert_eq!(
        text,
        format!(
            "[orchestrate] thread child (\"Title\") reported.\n{ORCHESTRATE_REPORT_LABEL}{report}"
        )
    );
    let cb = only_callback(&text);
    assert_eq!(
        (&cb.event, cb.report()),
        (
            &CallbackEvent::Ended("reported".into()),
            Some(report.as_str())
        )
    );

    for (output, expected_tail) in [("", "(no assistant output)"), ("done", "done")] {
        let text = assemble_report_callback(
            "child",
            "Title",
            "unreported",
            CallbackBody::Fallback(output),
            None,
        );
        assert!(text.starts_with(&format!(
            "[orchestrate] thread child (\"Title\") unreported.\n{ORCHESTRATE_FALLBACK_LABEL}"
        )));
        assert!(!text.contains("tokens:") && text.lines().last().unwrap() == expected_tail);
        let cb = only_callback(&text);
        assert_eq!(
            (&cb.event, cb.report()),
            (
                &CallbackEvent::Ended("unreported".into()),
                Some(expected_tail)
            )
        );
    }

    let usage = agent::TokenUsage {
        input_tokens: Some(100),
        cached_input_tokens: Some(25),
        output_tokens: Some(40),
        total_processed_tokens: Some(165),
        ..Default::default()
    };
    assert_eq!(
        assemble_report_callback(
            "child",
            "Title",
            "failed",
            CallbackBody::Failure("the provider closed"),
            Some(&usage)
        ),
        "[orchestrate] thread child (\"Title\") failed. tokens: input 100 (+25 cached), output 40, total 165.\nthe provider closed"
    );
}

#[test]
fn only_report_result_reaches_the_lead_and_a_silent_child_is_reminded_then_fallen_back() {
    use tcode_core::notice::{ORCHESTRATE_FALLBACK_LABEL, ORCHESTRATE_REPORT_LABEL};
    use tcode_core::settlement::AgentReport;

    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-orchestrate-report-result-test");
    let fleet = Fleet::new(
        cx,
        &test_store,
        ProviderKind::Codex,
        &["reporter", "silent"],
        |_| {},
    );
    let report = |text: &str| serde_json::json!({ "text": text });
    assert!(
        fleet
            .lead
            .control(cx, "report_result", report("nope"))
            .is_err()
    );
    let reporter = fleet.child("reporter");
    assert_eq!(
        reporter
            .control(cx, "report_result", report("the full reported RESULT"))
            .unwrap()["delivered_when"],
        "turn_ends"
    );

    reporter.play([
        persisted_assistant_event("working"),
        report_result_event("rep-1", "the full reported RESULT"),
        persisted_assistant_event("done"),
        completed_turn("turn-1"),
    ]);
    let silent = fleet.child("silent");
    silent.play([
        persisted_assistant_event("last message"),
        completed_turn("turn-1"),
    ]);
    let (reminder, text) = silent.next_turn(cx);
    assert_eq!(text, CHILD_REPORT_REMINDER);
    let delivered = fleet.callbacks(cx, &["reporter", "silent"]);
    assert_eq!(delivered.len(), 1);
    assert!(delivered[0].starts_with("[orchestrate] thread reporter (\""));
    assert!(
        delivered[0].contains(&format!(
            "reported.\n{ORCHESTRATE_REPORT_LABEL}the full reported RESULT"
        )) && !delivered[0].contains("done")
    );
    assert_eq!(
        (fleet.report(cx, "reporter"), fleet.report(cx, "silent")),
        (AgentReport::Reported, AgentReport::Expected)
    );

    reporter.play([
        ev::turn_started("turn-2"),
        persisted_assistant_event("Four of 10 done."),
        completed_turn("turn-2"),
    ]);
    silent.play([
        AgentEvent::TurnAccepted {
            delivery_id: reminder,
        },
        ev::turn_started("turn-2"),
        persisted_assistant_event("still nothing"),
        completed_turn("turn-2"),
    ]);
    let delivered = fleet.callbacks(cx, &["reporter", "silent"]);
    assert_eq!(delivered.len(), 1);
    assert!(
        delivered[0].starts_with("[orchestrate] thread silent (\"")
            && delivered[0].contains(&format!(
                "unreported.\n{ORCHESTRATE_FALLBACK_LABEL}still nothing"
            ))
    );
    assert_eq!(fleet.report(cx, "silent"), AgentReport::Unreported);
    assert!(next_command(&silent.commands).is_err());

    silent.play([ev::turn_started("turn-3")]);
    silent
        .control(cx, "report_result", report("late report"))
        .unwrap();
    silent.play([
        report_result_event("rep-2", "late report"),
        completed_turn("turn-3"),
        ev::turn_started("turn-4"),
        completed_turn("turn-4"),
    ]);
    let delivered = fleet.callbacks(cx, &["silent"]);
    assert!(
        delivered.len() == 1
            && delivered[0].contains(&format!("reported.\n{ORCHESTRATE_REPORT_LABEL}late report"))
    );
}

#[test]
fn a_child_waking_itself_reports_to_its_lead_once() {
    use tcode_core::settlement::AgentReport;
    const RECORDING: &str = include_str!("../fixtures/monitor_wakeups_child.jsonl");

    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-orchestrate-monitor-wakeups");
    let fleet = Fleet::new(cx, &test_store, ProviderKind::ClaudeCode, &["child"], |m| {
        if m.id == "child" {
            m.title = "改写样例说明（10 条）".into();
        }
    });
    let records: Vec<StoredEvent> = RECORDING
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let last_turn = records
        .iter()
        .rev()
        .find_map(|r| match &r.event {
            AgentEvent::TurnCompleted { turn_id, .. } => Some(turn_id.clone()),
            _ => None,
        })
        .unwrap();
    let child = fleet.child("child");
    for record in records
        .into_iter()
        .skip_while(|r| !matches!(&r.event, AgentEvent::TurnStarted { .. }))
        .skip(1)
    {
        let monitor_started = matches!(&record.event, AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { name, .. }, .. }) if name == "Monitor");
        if matches!(&record.event, AgentEvent::TurnCompleted { turn_id, .. } if *turn_id == last_turn)
        {
            child.play([AgentEvent::BackgroundTasksChanged { count: 0 }]);
        }
        child.play([record.event]);
        if monitor_started {
            child.play([AgentEvent::BackgroundTasksChanged { count: 1 }]);
        }
    }
    let callbacks = fleet.callbacks(cx, &["child"]);
    assert_eq!(callbacks.len(), 1);
    assert!(
        callbacks[0]
            .starts_with("[orchestrate] thread child (\"改写样例说明（10 条）\") reported.")
            && callbacks[0].ends_with("\n<report>")
    );
    assert!(!callbacks.iter().any(|t| t.contains("of 10 done")));
    assert!(
        std::iter::from_fn(|| next_command(&child.commands).ok())
            .all(|c| !matches!(c, SessionCommand::SendTurn { .. }))
    );
    assert_eq!(fleet.report(cx, "child"), AgentReport::Reported);
}

#[test]
fn a_follow_up_to_an_unloaded_subagent_is_not_answered_by_its_earlier_report() {
    use tcode_core::settlement::AgentReport;
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-subagent-follow-up-unloaded");
    let cwd = store.root().join("child");
    stored_thread(&store, "child", ProviderKind::Codex, &cwd, |c| {
        c.parent_session_id = Some("parent".into());
        c.expectation = Some(ChildExpectation {
            state: AgentReport::Reported,
            delivered_item: Some("rep-old".into()),
            ..ChildExpectation::opened(1)
        });
    });
    let earlier = cx.now_millis();
    cx.clock.advance(Duration::from_secs(60));
    for e in [
        ev::turn_started("turn-1"),
        report_result_event("rep-old", "the earlier report"),
        completed_turn("turn-1"),
    ] {
        store.append_event("child", earlier, &e).unwrap();
    }
    let fleet = Fleet::new(cx, &store, ProviderKind::Codex, &[], |_| {});
    assert_eq!(
        fleet.dispatch(cx, &["child"], "One more check")["results"][0]["outcome"],
        "applied"
    );
    let child = fleet.providers.started_in(cx, &cwd);
    child.start_turn(cx, "turn-2");
    child.play([
        persisted_assistant_event("checked, no report"),
        completed_turn("turn-2"),
    ]);
    assert_eq!(child.next_turn(cx).1, CHILD_REPORT_REMINDER);
    cx.run_until_parked();
    assert!(
        next_command(&fleet.lead.commands).is_err()
            && fleet.report(cx, "child") == AgentReport::Expected
    );
}

#[test]
fn send_to_child_whose_cwd_was_removed_reports_the_start_failure() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-orchestrate-send-missing-cwd-test");
    let cwd = test_store.root().join("child");
    std::fs::create_dir_all(&cwd).unwrap();
    run_git(&cwd, &["init", "-b", "main"]).unwrap();
    let fleet = Fleet::new(cx, &test_store, ProviderKind::Codex, &["child"], |m| {
        m.project_id = Some("project".into());
    });
    cx.run_until(|s| s.git_status.contains_key("child"));
    std::fs::write(cwd.join("part.txt"), "done\n").unwrap();
    let child = fleet.child("child");
    child.play([
        report_result_event("rep-1", "old report"),
        completed_turn("turn-1"),
    ]);
    assert!(fleet.lead.next_steer(cx).ends_with("\nold report"));
    cx.run_until(
        |s| matches!(s.git_status.get("child"), Some(Ok(st)) if st.has_working_tree_changes),
    );

    cx.clock.advance(RESIDENT_IDLE_GRACE);
    assert!(matches!(child.next_command(cx), SessionCommand::Shutdown));
    std::fs::remove_dir_all(&cwd).unwrap();
    fleet.providers.refuse_in(
        &cwd,
        format!("working directory `{}` no longer exists", cwd.display()),
    );
    cx.drain_outgoing();
    assert_eq!(
        fleet.dispatch(cx, &["child"], "continue")["results"][0]["outcome"],
        "applied"
    );
    let failed = fleet.lead.next_steer(cx);
    assert_eq!(
        failed,
        format!(
            "[orchestrate] thread child (\"{}\") failed.\nfailed to spawn provider process: working directory `{}` no longer exists",
            cx.seen().session("child").unwrap().title,
            cwd.display()
        )
    );
    assert!(cx.seen().notifications().iter().any(|n| matches!(n, RuntimeEvent::Error(RuntimeError::WorkingDirectoryMissing { session_id, project_id: Some(pid), cwd: m }) if session_id == "child" && pid == "project" && m == &cwd)));
    assert_eq!(
        fleet
            .lead
            .control(
                cx,
                "get_thread",
                serde_json::json!({ "thread_id": "child" })
            )
            .unwrap()["report"],
        "failed"
    );
}

#[test]
fn child_native_approval_callback_and_respond_approval_preserve_options_and_scope() {
    use agent::ApprovalOptionKind::{AllowAlways, AllowOnce, RejectOnce};
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-native-child-approvals");
    stored_thread(
        &store,
        "other-parent",
        ProviderKind::Codex,
        &store.root().join("other"),
        |_| {},
    );
    let fleet = Fleet::new(cx, &store, ProviderKind::Codex, &["child"], |_| {});
    let other = first_turn(&fleet.state, cx, &fleet.providers, "other-parent", 2);
    let (state, child) = (&fleet.state, fleet.child("child"));
    let respond = |cx: &mut TestAppContext,
                   caller: &Played,
                   approval: Option<&str>,
                   option: Option<&str>,
                   cancel: bool| {
        caller.control(cx, "respond_approval", serde_json::json!({"thread_id": "child", "approval_id": approval, "option": option, "cancel": cancel}))
    };
    let pending = |cx: &TestAppContext| cx.seen().status("child").pending_approvals.len();
    for (n, mode) in [
        ChildApprovalMode::Orchestrator,
        ChildApprovalMode::Auto,
        ChildApprovalMode::Manual,
        ChildApprovalMode::AlwaysAllow,
    ]
    .into_iter()
    .enumerate()
    {
        state.patch(cx, SettingsPatch::OrchestrateChildApproval(mode));
        let request_id = format!("request-{n}");
        let options = if mode == ChildApprovalMode::AlwaysAllow {
            vec![agent::ApprovalOption {
                id: "Reject:Native".into(),
                label: "Reject".into(),
                kind: RejectOnce,
            }]
        } else {
            vec![
                agent::ApprovalOption {
                    id: "Allow:Native".into(),
                    label: "Native allowance".into(),
                    kind: AllowOnce,
                },
                agent::ApprovalOption {
                    id: "Reject:Native".into(),
                    label: "Reject".into(),
                    kind: RejectOnce,
                },
            ]
        };
        child.play([AgentEvent::ApprovalRequested(agent::ApprovalRequest {
            parent_item_id: None,
            id: request_id.clone(),
            turn_id: None,
            kind: agent::ApprovalKind::ToolUse {
                name: "mcp__tcode_control__report_result".into(),
                input: serde_json::json!({}),
                detail: "Native MCP consent".into(),
            },
            reason: None,
            blocked_path: None,
            options: options.clone(),
        })]);
        let text = fleet.lead.next_steer(cx);
        assert!(next_command(&child.commands).is_err() && text.contains(&request_id));
        let offered: Vec<agent::ApprovalOption> = serde_json::from_str(
            text.split_once("Native options: ")
                .unwrap()
                .1
                .split_once(". ")
                .unwrap()
                .0,
        )
        .unwrap();
        assert_eq!(offered, options);
        let manual = mode == ChildApprovalMode::Manual;
        assert!(if manual {
            text.contains("The user answers it.")
        } else {
            text.contains("respond_approval") && text.contains("option: <exact id> or cancel: true")
        });
        let refusals = [
            (
                &other,
                None,
                Some("Reject:Native"),
                false,
                "not your subagent",
            ),
            (
                &fleet.lead,
                Some("missing"),
                Some("Reject:Native"),
                false,
                "is not pending",
            ),
            (
                &fleet.lead,
                None,
                Some("invented-id"),
                false,
                "valid option ids",
            ),
            (&fleet.lead, None, Some("Reject:Native"), true, "never both"),
            (&fleet.lead, None, None, false, "never both"),
        ];
        let manual_refusal = [(
            &fleet.lead,
            None,
            Some("Reject:Native"),
            false,
            "subagent approvals is manual",
        )];
        for (caller, approval, option, cancel, err) in if manual {
            &manual_refusal[..]
        } else {
            &refusals[..]
        } {
            assert!(
                respond(cx, caller, *approval, *option, *cancel)
                    .unwrap_err()
                    .contains(err)
            );
            assert!(next_command(&child.commands).is_err() && pending(cx) == 1);
        }
        assert!(
            cx.seen()
                .status("parent")
                .child_requests
                .iter()
                .any(|w| w.child_id == "child" && w.approvals.iter().any(|r| r.id == request_id))
        );
        let chosen = offered[0].id.clone();
        if manual {
            state.cmd_ok(
                cx,
                Command::RespondApproval {
                    session_id: "child".into(),
                    request_id: request_id.clone(),
                    decision: ApprovalDecision::Cancel,
                },
            );
        } else {
            assert_eq!(
                respond(cx, &fleet.lead, None, Some(&chosen), false).unwrap()["approval_id"],
                request_id
            );
        }
        let SessionCommand::RespondApproval {
            request_id: delivered,
            decision,
        } = child.next_command(cx)
        else {
            panic!("approval response")
        };
        assert_eq!(
            (&delivered, &decision),
            (
                &request_id,
                &if manual {
                    ApprovalDecision::Cancel
                } else {
                    ApprovalDecision::Option(chosen)
                }
            )
        );
        cx.run_until_parked();
        assert!(pending(cx) == 0 && cx.seen().status("parent").child_requests.is_empty());
        assert_eq!(
            cx.seen()
                .timeline("parent")
                .child_request_answers
                .get(&("child".into(), request_id)),
            Some(&agent::ChildRequestAnswer::Approval {
                decision,
                label: (!manual).then(|| offered[0].label.clone())
            })
        );
    }
    state.patch(
        cx,
        SettingsPatch::OrchestrateChildApproval(ChildApprovalMode::AlwaysAllow),
    );
    for (n, kinds, expected) in [
        (
            0,
            vec![RejectOnce, AllowOnce, AllowAlways, AllowOnce],
            "native-2",
        ),
        (1, vec![RejectOnce, AllowOnce], "native-1"),
    ] {
        let request_id = format!("automatic-{n}");
        let opts: Vec<_> = kinds
            .iter()
            .enumerate()
            .map(|(i, k)| (format!("native-{i}"), "Native choice".to_string(), *k))
            .collect();
        let refs: Vec<_> = opts
            .iter()
            .map(|(id, l, k)| (id.as_str(), l.as_str(), *k))
            .collect();
        child.play([ev::approval(&request_id, "cargo check", &refs)]);
        assert!(
            matches!(child.next_command(cx), SessionCommand::RespondApproval { request_id: d, decision: ApprovalDecision::Option(o) } if d == request_id && o == expected)
        );
        child.fence(cx, "child");
        assert!(next_command(&fleet.lead.commands).is_err() && pending(cx) == 0);
    }
}

#[test]
fn control_calls_in_a_members_turn_stay_inside_the_space() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-space");
    let root = store.root().join("project-a");
    let mut project = Project::from_root(root.clone());
    project.id = "a".into();
    store.upsert_project(&project).unwrap();
    for (id, p) in [
        ("caller", "a"),
        ("same", "a"),
        ("other", "b"),
        ("loose", "a"),
    ] {
        stored_thread(&store, id, ProviderKind::Codex, &root, |m| {
            m.project_id = Some(p.into());
            if id == "loose" {
                m.option_selections = vec![agent::OptionSelection {
                    id: "permissions".into(),
                    value: "full_access".into(),
                }];
            }
        });
    }
    let (state, providers) = controlled_host(cx, &store);
    let member = |rev, policy| tcode_protocol::Principal::Space {
        policy_revision: rev,
        space_id: "s".into(),
        space_name: "Shared".into(),
        project_ids: vec!["a".into()],
        device_id: "phone".into(),
        device_name: "Phone".into(),
        policy,
    };
    let shared = || tcode_protocol::SpacePolicy {
        git_remote: false,
        approval: tcode_protocol::SpaceApproval::NoUnrestricted,
        ..tcode_protocol::SpacePolicy::unrestricted()
    };
    state
        .query_as(cx, member(1, shared()), tcode_protocol::Query::Ping)
        .unwrap();
    let get = |id: &str| serde_json::json!({ "thread_id": id });

    let caller = first_turn(&state, cx, &providers, "caller", 0);
    assert!(
        caller.control(cx, "get_thread", get("other")).is_ok()
            && caller
                .control(cx, "get_settings", serde_json::json!({}))
                .is_ok()
    );
    caller.play([completed_turn("turn")]);
    cx.run_until_seen(|v| v.status("caller").running_turn.is_none());

    state
        .command_as(
            cx,
            member(1, shared()),
            Command::SendTurn {
                session_id: "caller".into(),
                text: "go".into(),
                attachment_paths: vec![],
            },
        )
        .unwrap();
    caller.start_turn(cx, "member-turn");
    cx.run_until_seen(|v| v.status("caller").running_turn.is_some());
    assert!(caller.control(cx, "get_thread", get("same")).is_ok());
    assert!(
        caller
            .control(cx, "get_thread", get("other"))
            .unwrap_err()
            .contains("outside")
    );
    assert!(
        caller
            .control(
                cx,
                "git",
                serde_json::json!({ "thread_id": "same", "op": "push" })
            )
            .unwrap_err()
            .contains("pushing and pulling")
    );
    assert!(
        caller
            .control(cx, "get_settings", serde_json::json!({}))
            .unwrap_err()
            .contains("in this space")
    );
    let to_loose = |cx: &mut TestAppContext, mode: Option<&str>| {
        let mut args = serde_json::json!({ "thread_ids": ["loose"], "text": "now" });
        if let Some(mode) = mode {
            args["mode"] = mode.into();
        }
        caller.control(cx, "send_message", args).unwrap()["results"][0].clone()
    };
    let sent = [
        to_loose(cx, None),
        to_loose(cx, Some("steer")),
        to_loose(cx, Some("queue")),
    ];
    assert_eq!(
        sent.each_ref().map(|result| result["outcome"].clone()),
        ["skipped", "skipped", "applied"],
        "only a message that would set the thread running now is refused"
    );
    assert_eq!(
        sent[2]["delivery"], "queued",
        "a message the space holds back is said to start a turn"
    );

    providers.hold();
    let child = caller.control(cx, "start_thread", serde_json::json!({ "subagent": true, "provider": "codex", "message": "work", "request_id": "child" })).unwrap()["thread_id"].as_str().unwrap().to_owned();
    caller
        .control(
            cx,
            "send_message",
            serde_json::json!({ "thread_ids": ["same"], "text": "more", "mode": "queue" }),
        )
        .unwrap();
    state
        .query_as(
            cx,
            member(2, tcode_protocol::SpacePolicy::new_space()),
            tcode_protocol::Query::Ping,
        )
        .unwrap();
    for id in [child.as_str(), "same"] {
        state.open(cx, id);
        assert!(
            cx.seen()
                .status(id)
                .queued_messages
                .iter()
                .any(|m| m.space_held)
        );
    }
    providers.let_go();
}

#[test]
fn child_questions_reach_the_lead_and_respond_input_answers_them() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-child-questions");
    let fleet = Fleet::new(cx, &store, ProviderKind::Codex, &["child"], |_| {});
    let (state, child) = (&fleet.state, fleet.child("child"));
    let respond =
        |cx: &mut TestAppContext, caller: &Played, q: Option<&str>, answers: serde_json::Value| {
            caller.control(
                cx,
                "respond_input",
                serde_json::json!({ "thread_id": "child", "question_id": q, "answers": answers }),
            )
        };
    let questions: Vec<agent::UserInputQuestion> = serde_json::from_str(
        r#"[{"id":"lang","header":"Language","question":"Which language?","options":[{"label":"Rust","description":"Native"}],"multi_select":false,"prefill":null,"optional":false},{"id":"targets","header":"Targets","question":"Which targets?","options":[{"label":"ios","description":""},{"label":"android","description":""}],"multi_select":true,"prefill":null,"optional":false}]"#,
    ).unwrap();
    for (n, mode, delivery) in [
        (
            0,
            ChildApprovalMode::Auto,
            agent::UserInputDelivery::Blocking,
        ),
        (
            1,
            ChildApprovalMode::Manual,
            agent::UserInputDelivery::Async,
        ),
    ] {
        state.patch(cx, SettingsPatch::OrchestrateChildApproval(mode));
        let request_id = format!("question-{n}");
        child.play([AgentEvent::UserInputRequested {
            request_id: request_id.clone(),
            parent_item_id: None,
            questions: questions.clone(),
            delivery,
        }]);
        let text = fleet.lead.next_steer(cx);
        assert!(next_command(&child.commands).is_err() && text.contains(&request_id));
        let asked: Vec<agent::UserInputQuestion> = serde_json::from_str(
            text.split_once("Questions: ")
                .unwrap()
                .1
                .split_once(". ")
                .unwrap()
                .0,
        )
        .unwrap();
        assert_eq!(asked, questions);
        assert!(text.contains(if delivery.is_blocking() {
            "blocked until"
        } else {
            "keeps working"
        }));
        assert!(text.contains(if mode == ChildApprovalMode::Manual {
            "The user answers it."
        } else {
            "respond_input"
        }));
        for (req, ans, err) in [
            (
                Some("missing"),
                serde_json::json!({"lang": "Rust", "targets": []}),
                "request missing is not pending",
            ),
            (
                None,
                serde_json::json!({"lang": "Rust", "colour": "red"}),
                "unknown question id",
            ),
            (
                None,
                serde_json::json!({"lang": "Rust"}),
                "missing answers for question ids [\"targets\"]",
            ),
        ] {
            assert!(
                respond(cx, &fleet.lead, req, ans)
                    .unwrap_err()
                    .contains(err)
                    && next_command(&child.commands).is_err()
            );
        }
        assert!(cx.seen().status("parent").child_requests.iter().any(|w| {
            w.child_id == "child"
                && w.user_input
                    .as_ref()
                    .is_some_and(|p| p.request_id == request_id)
        }));
        let answers = serde_json::json!({"lang": "Rust", "targets": ["ios", "android"]});
        assert_eq!(
            respond(cx, &fleet.lead, Some(&request_id), answers.clone()).unwrap()["request_id"],
            request_id
        );
        let SessionCommand::RespondUserInput {
            request_id: delivered,
            answers: sent,
        } = child.next_command(cx)
        else {
            panic!("answer")
        };
        assert_eq!(
            (&delivered, &serde_json::Value::Object(sent.clone())),
            (&request_id, &answers)
        );
        child.play([AgentEvent::UserInputResolved {
            request_id: request_id.clone(),
            answers: sent.clone(),
        }]);
        cx.run_until_seen(|v| v.status("child").pending_user_input.is_none());
        assert!(cx.seen().status("parent").child_requests.is_empty());
        assert_eq!(
            cx.seen()
                .timeline("parent")
                .child_request_answers
                .get(&("child".into(), request_id)),
            Some(&agent::ChildRequestAnswer::Input { answers: sent })
        );
        assert!(
            respond(cx, &fleet.lead, None, serde_json::json!({}))
                .unwrap_err()
                .contains("has no pending user-input request")
        );
    }
}

#[test]
fn an_unreported_fallback_is_the_final_message_of_the_last_turn() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-orchestrate-fallback-final-message-test");
    let fleet = Fleet::new(cx, &test_store, ProviderKind::Codex, &["child"], |_| {});
    let child = fleet.child("child");
    child.play([completed_turn("turn-1")]);
    let (reminder, text) = child.next_turn(cx);
    assert_eq!(text, CHILD_REPORT_REMINDER);
    child.play([
        AgentEvent::TurnAccepted {
            delivery_id: reminder,
        },
        ev::turn_started("turn-2"),
    ]);
    let report = format!("Complete answer.\n{}", "full detail ".repeat(80));
    child.play([
        ev::assistant("preamble", "Earlier tool preamble."),
        ev::completed(item::reasoning("reasoning", "private reasoning")),
        ev::assistant("final-1", "Complete "),
        ev::assistant(
            "final-2",
            &format!("answer.\n{}", "full detail ".repeat(80)),
        ),
        completed_turn("turn-2"),
    ]);
    assert!(fleet.lead.next_steer(cx).ends_with(&format!(
        "{}{report}",
        tcode_core::notice::ORCHESTRATE_FALLBACK_LABEL
    )));
}

#[test]
fn a_disabled_leads_child_report_waits_instead_of_steering() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("disabled-lead-report");
    let fleet = Fleet::new(cx, &store, ProviderKind::Codex, &["child"], |_| {});
    let toggle = |enabled| Command::UpdateProfileSettings {
        profile_id: Settings::builtin_profile_id(ProviderKind::Codex).into(),
        patch: ProfileSettingsPatch::SetEnabled { enabled },
    };
    fleet.state.cmd_ok(cx, toggle(false));
    fleet.child("child").play([
        report_result_event("report", "retained report"),
        completed_turn("turn-1"),
    ]);
    fleet.child("child").fence(cx, "child");
    let queued = &cx.seen().status("parent").queued_messages;
    assert!(
        queued.len() == 1
            && queued[0].text.ends_with("retained report")
            && next_command(&fleet.lead.commands).is_err()
    );
    fleet.lead.play([completed_turn("turn")]);
    fleet.lead.fence(cx, "parent");
    fleet.state.cmd_ok(cx, toggle(true));
    assert!(fleet.lead.next_turn(cx).1.ends_with("retained report"));
}

#[test]
fn a_report_joins_a_turn_only_once_the_turns_own_message_is_taken() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("report-before-acceptance");
    let fleet = Fleet::new(cx, &store, ProviderKind::Grok, &["child"], |_| {});
    fleet.lead.play([completed_turn("turn")]);
    fleet.lead.fence(cx, "parent");
    fleet.state.send(cx, "parent", "Next step");
    let (delivery_id, _) = fleet.lead.next_turn(cx);
    fleet.child("child").play([
        report_result_event("report", "the build is green"),
        completed_turn("turn-1"),
    ]);
    fleet.child("child").fence(cx, "child");

    fleet.lead.play([ev::turn_started("turn-2")]);
    fleet.lead.fence(cx, "parent");
    assert!(
        next_command(&fleet.lead.commands).is_err(),
        "the report is steered before the turn's own message is taken"
    );
    fleet.lead.play([AgentEvent::TurnAccepted { delivery_id }]);
    assert!(fleet.lead.next_steer(cx).ends_with("the build is green"));
}

#[test]
fn a_report_arriving_while_the_leads_turn_starts_is_steered_into_it() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("report-while-starting");
    let fleet = Fleet::new(cx, &store, ProviderKind::Codex, &["child"], |_| {});
    fleet.lead.play([completed_turn("turn")]);
    fleet.lead.fence(cx, "parent");
    fleet.state.send(cx, "parent", "Next step");
    let (delivery_id, _) = fleet.lead.next_turn(cx);
    fleet.child("child").play([
        report_result_event("report", "the build is green"),
        completed_turn("turn-1"),
    ]);
    fleet.child("child").fence(cx, "child");
    let pending: Vec<_> = cx
        .seen()
        .status("parent")
        .queued_messages
        .iter()
        .map(|message| message.pending)
        .collect();
    assert_eq!(
        pending,
        [None, Some(tcode_protocol::QueuedPending::Joining)]
    );
    assert!(next_command(&fleet.lead.commands).is_err());

    fleet.lead.play([
        AgentEvent::TurnAccepted { delivery_id },
        ev::turn_started("turn-2"),
    ]);
    let SessionCommand::Steer {
        request_id, text, ..
    } = fleet.lead.next_command(cx)
    else {
        panic!("the report joins the turn that started");
    };
    assert!(text.ends_with("the build is green"), "{text}");
    let undelivered = |cx: &TestAppContext| {
        cx.seen()
            .session("child")
            .and_then(|meta| meta.expectation.clone())
            .and_then(|expectation| expectation.undelivered)
    };
    assert!(undelivered(cx).is_some());
    fleet.lead.play([AgentEvent::SteerAccepted { request_id }]);
    fleet.lead.fence(cx, "parent");
    assert_eq!(
        undelivered(cx),
        None,
        "the report is taken when the steer is"
    );
}

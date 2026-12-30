use super::*;

#[test]
fn settings_updates_apply_live_when_supported_and_restart_after_background_work() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-refused-settings-test");
    let (state, _providers, actor) =
        settings_scene(cx, &test_store, "refused-settings", 0, "claude-sonnet-4-6");
    state.send(cx, "refused-settings", "go");
    assert!(matches!(
        actor.next_command(cx),
        SessionCommand::ApplySettings { .. }
    ));
    actor.play([AgentEvent::SettingsApplied { applied: false }]);
    assert!(matches!(actor.next_command(cx), SessionCommand::Shutdown));

    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-background-restart-test");
    let (state, providers, actor) = settings_scene(
        cx,
        &test_store,
        "background-restart",
        1,
        "claude-sonnet-4-6",
    );
    let effort = ev::select("reasoningEffort", "low");
    set_option(
        &state,
        cx,
        "background-restart",
        &effort.id,
        effort.value.clone(),
    );
    state.send(cx, "background-restart", "on the new model");
    let SessionCommand::ApplySettings {
        model,
        option_selections,
    } = actor.next_command(cx)
    else {
        panic!("expected settings first");
    };
    assert_eq!(model.as_deref(), Some("claude-sonnet-4-6"));
    assert!(option_selections.contains(&effort), "{option_selections:?}");
    assert!(next_command(&actor.commands).is_err());
    actor.play([AgentEvent::SettingsApplied { applied: true }]);
    let (delivery_id, _) = actor.next_turn(cx);
    actor.play([AgentEvent::TurnAccepted { delivery_id }]);
    actor.fence(cx, "background-restart");
    assert!(
        !cx.seen()
            .timeline("background-restart")
            .entries
            .iter()
            .any(|e| matches!(e.content, EntryContent::SettingsKept))
    );
    let status = cx.seen().status("background-restart");
    assert!(!status.model_pending_restart && !status.options_pending_restart);
    actor.play([
        ev::turn_started("on-the-new-model"),
        completed_turn("on-the-new-model"),
    ]);
    actor.fence(cx, "background-restart");

    state
        .set_model(
            cx,
            "background-restart",
            ProviderKind::ClaudeCode,
            Some("claude-opus-4-8"),
            None,
        )
        .unwrap();
    state.send(cx, "background-restart", "goes out beside the task");
    assert!(matches!(
        actor.next_command(cx),
        SessionCommand::ApplySettings { .. }
    ));
    actor.play([AgentEvent::SettingsApplied { applied: false }]);
    let (delivery_id, text) = actor.next_turn(cx);
    assert_eq!(text, "goes out beside the task");
    actor.play([AgentEvent::TurnAccepted { delivery_id }]);
    actor.fence(cx, "background-restart");
    assert!(matches!(
        cx.seen()
            .timeline("background-restart")
            .entries
            .last()
            .unwrap()
            .content,
        EntryContent::SettingsKept
    ));
    actor.play([
        ev::turn_started("beside-the-task"),
        completed_turn("beside-the-task"),
    ]);
    actor.fence(cx, "background-restart");
    assert!(next_command(&actor.commands).is_err());

    actor.play([AgentEvent::BackgroundTasksChanged { count: 0 }]);
    actor.fence(cx, "background-restart");
    assert!(next_command(&actor.commands).is_err());

    providers.hold();
    state.send(cx, "background-restart", "takes the new model");
    assert!(matches!(actor.next_command(cx), SessionCommand::Shutdown));
    assert_eq!(
        cx.seen()
            .status("background-restart")
            .queued_messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["takes the new model"]
    );
    providers.let_go();
}

#[test]
fn background_work_is_listed_stopped_and_moved_where_the_harness_can() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-background-stop-test");
    stored_thread(
        &test_store,
        "lists",
        ProviderKind::ClaudeCode,
        &test_store.root().join("lists"),
        |_| {},
    );
    stored_thread(
        &test_store,
        "cannot",
        ProviderKind::Pi,
        &test_store.root().join("cannot"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let task = agent::BackgroundTask {
        id: "bl5ti808a".into(),
        name: "sleep 300".into(),
        kind: agent::BackgroundKind::Command,
        item_id: Some("toolu-sleep".into()),
        started_at: 1,
        started_reported: false,
    };
    let listed = |cx: &TestAppContext| cx.seen().status("lists").background_tasks.clone();
    let actor = first_turn(&state, cx, &providers, "lists", 0);
    let backgrounded = |id: &str| AgentEvent::ItemBackgrounded {
        item_id: id.into(),
        parent_item_id: None,
    };
    actor.play([
        ev::started(item::cmd(
            "toolu-sleep",
            "sleep 300",
            ItemStatus::InProgress,
        )),
        backgrounded("toolu-sleep"),
        ev::started(item::subagent(
            "toolu-review",
            None,
            "general",
            "Review the migration",
            ItemStatus::InProgress,
        )),
        backgrounded("toolu-review"),
        ev::started(item::with_parent(
            item::cmd(
                "toolu-review-read",
                "cat migration.sql",
                ItemStatus::InProgress,
            ),
            "toolu-review",
        )),
        AgentEvent::BackgroundTaskList {
            tasks: vec![task.clone()],
        },
    ]);
    actor.fence(cx, "lists");
    assert_eq!(
        cx.seen().activity("lists").unwrap().background,
        tcode_protocol::BackgroundActivity {
            tasks: 2,
            agents: 0
        }
    );
    let unlisted = |listed: &[BackgroundTaskStatus]| {
        listed
            .iter()
            .find(|s| s.task.id == "toolu-review")
            .map(|s| (s.listed, s.ended, s.task.kind, s.task.name.clone()))
    };
    let now = listed(cx);
    assert_eq!(
        (
            now.len(),
            &now[0].task,
            now[0].listed,
            now[0].stopping_since
        ),
        (2, &task, true, None)
    );
    assert_eq!(
        unlisted(&now),
        Some((
            false,
            false,
            agent::BackgroundKind::Agent,
            "Review the migration".into()
        ))
    );
    let pi = first_turn(&state, cx, &providers, "cannot", 1);

    let review = cx.seen().mirror("toolu-review").unwrap().id.clone();
    state.open(cx, &review);
    let movable = |id: &str| {
        let control = cx.seen().status(id).background_control;
        control.is_some_and(|control| control.move_running)
    };
    assert!(movable("lists") && !movable("cannot"));
    assert!(!movable(&review), "its commands run in the lead's harness");

    for (session_id, task_id) in [
        ("lists", Some(task.id.clone())),
        ("lists", None),
        ("cannot", None),
    ] {
        let _ = state.command(
            cx,
            Command::StopBackgroundTask {
                session_id: session_id.into(),
                task_id,
            },
        );
    }
    for session_id in ["lists", "cannot"] {
        let _ = state.command(
            cx,
            Command::MoveToBackground {
                session_id: session_id.into(),
                item_id: "toolu-build".into(),
            },
        );
    }
    assert!(
        matches!(actor.next_command(cx), SessionCommand::StopBackgroundTask { task_id: Some(id) } if id == task.id)
    );
    assert!(matches!(
        actor.next_command(cx),
        SessionCommand::StopBackgroundTask { task_id: None }
    ));
    assert!(
        matches!(actor.next_command(cx), SessionCommand::MoveToBackground { item_id } if item_id == "toolu-build")
    );
    assert!(next_command(&actor.commands).is_err());
    assert!(next_command(&pi.commands).is_err());
    assert!(listed(cx)[0].stopping_since.is_some());

    actor.play([AgentEvent::BackgroundTaskList { tasks: Vec::new() }]);
    actor.fence(cx, "lists");
    let now = listed(cx);
    let sleep = now
        .iter()
        .find(|s| s.task.id == "toolu-sleep")
        .expect("call still open");
    assert!(
        sleep.ended && !sleep.listed && sleep.stopping_since.is_none(),
        "{sleep:?}"
    );
    assert_eq!(unlisted(&now).map(|(_, ended, ..)| ended), Some(false));

    // Interrupting a thread with only background work does not stop it.
    actor.play([completed_turn("turn")]);
    cx.run_until_seen(|v| v.status("lists").running_turn.is_none());
    let _ = state.command(
        cx,
        Command::Interrupt {
            session_id: "lists".into(),
        },
    );
    assert!(next_command(&actor.commands).is_err());
    assert!(!cx.seen().status("lists").stopping);
}

#[test]
fn force_terminate_kills_a_harness_that_does_not_answer_a_stop() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-force-terminate-test");
    stored_thread(
        &test_store,
        "unanswering",
        ProviderKind::ClaudeCode,
        &test_store.root().join("thread"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    let actor = first_turn(&state, cx, &providers, "unanswering", 0);
    state.cmd_ok(
        cx,
        Command::Interrupt {
            session_id: "unanswering".into(),
        },
    );
    assert!(matches!(actor.next_command(cx), SessionCommand::Interrupt));
    let status = cx.seen().status("unanswering");
    assert!(status.stopping && status.stopping_since.is_some());

    state.cmd_ok(
        cx,
        Command::ForceTerminate {
            session_id: "unanswering".into(),
        },
    );
    assert!(matches!(actor.next_command(cx), SessionCommand::Shutdown));
    cx.run_until_seen(|v| has_record(v, "unanswering", is_turn_end));
    assert_eq!(
        cx.seen()
            .timeline("unanswering")
            .turns
            .last()
            .unwrap()
            .status,
        Some(TurnStatus::Interrupted)
    );
    let status = cx.seen().status("unanswering");
    assert!(!status.stopping && !status.activity.turn_running);
}

#[test]
fn a_stop_while_the_provider_starts_hands_the_message_back_and_force_quit_ends_the_start() {
    const ROLE: &str = "TCODE_TEST_SILENT_AGENT";
    const NAME: &str = "app::tests::background::a_stop_while_the_provider_starts_hands_the_message_back_and_force_quit_ends_the_start";
    if std::env::var_os(ROLE).is_some() {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        return;
    }
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-stop-while-starting-test");
    let cwd = test_store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let project = Project::from_root(cwd.clone());
    test_store.upsert_project(&project).unwrap();
    let (ended_tx, ended) = smol::channel::unbounded();
    let launcher = ProviderLauncher(Arc::new(move |_, mut options: SessionOptions| {
        options.acp = Some(agent::AcpAgent {
            id: "silent".into(),
            name: "Silent".into(),
            launch: agent::AcpLaunch::Binary {
                command: std::env::current_exe().unwrap(),
                args: vec!["--exact".into(), NAME.into(), "--quiet".into()],
                env: vec![(ROLE.into(), "1".into())],
            },
        });
        let ended = ended_tx.clone();
        Box::pin(async move {
            let started = agent::start_session(ProviderKind::Acp, options).await;
            let _ = ended.send(started.is_err()).await;
            started
        })
    }));
    let state = cx.new_entity({
        let mut s = TestClientState::new((*test_store).clone());
        s.set_provider_launcher(launcher);
        s
    });
    let CommandResponse::SessionId(Some(session_id)) = state.cmd_ok(
        cx,
        Command::StartDraft {
            project_id: project.id,
            cwd,
        },
    ) else {
        panic!("host starts draft");
    };
    state.open(cx, &session_id);
    state.dispatch_command(
        cx,
        2,
        Command::SendTurn {
            session_id: session_id.clone(),
            text: "start".into(),
            attachment_paths: Vec::new(),
        },
    );
    cx.run_until_seen(|v| v.status(&session_id).preparing_turn);

    let Ok(CommandResponse::Unsent(unsent)) = state.command(
        cx,
        Command::Interrupt {
            session_id: session_id.clone(),
        },
    ) else {
        panic!("expected Unsent from interrupt");
    };
    assert!(unsent.len() == 1 && unsent[0].text == "start");
    assert!(ended.try_recv().is_err());
    let status = cx.seen().status(&session_id);
    assert!(status.stopping && status.queued_messages.is_empty());

    state.dispatch_command(
        cx,
        4,
        Command::ForceTerminate {
            session_id: session_id.clone(),
        },
    );
    assert_eq!(ended.recv_blocking(), Ok(true));
    cx.run_until_seen(|v| {
        let s = v.status(&session_id);
        !s.preparing_turn && !s.stopping && !s.activity.working
    });
}

#[test]
fn a_report_reaches_a_lead_whose_restart_waits_for_background_work() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-background-report-test");
    let fleet = Fleet::new(cx, &test_store, ProviderKind::ClaudeCode, &["child"], |m| {
        m.model = Some("claude-opus-4-8".into())
    });
    fleet.lead.play([
        AgentEvent::BackgroundTasksChanged { count: 1 },
        completed_turn("turn"),
    ]);
    cx.run_until_seen(|v| v.status("parent").running_turn.is_none());
    fleet.state.cmd_ok(
        cx,
        Command::SetActiveModel {
            session_id: "parent".into(),
            provider: ProviderKind::ClaudeCode,
            model: Some("claude-sonnet-4-6".into()),
            profile_id: None,
        },
    );
    fleet.child("child").play([
        report_result_event("rep-1", "the report"),
        completed_turn("turn-1"),
    ]);
    assert!(matches!(
        fleet.lead.next_command(cx),
        SessionCommand::ApplySettings { .. }
    ));
    fleet
        .lead
        .play([AgentEvent::SettingsApplied { applied: false }]);
    assert!(fleet.lead.next_turn(cx).1.contains("the report"));
}

#[test]
fn a_report_queued_when_the_host_stops_reaches_the_lead_once_after_it_starts() {
    let test_store = TestStore::new("tcode-report-restart-test");
    let cx = &mut TestAppContext::default();
    let fleet = Fleet::new(cx, &test_store, ProviderKind::Cursor, &["child"], |_| {});
    fleet.child("child").play([AgentEvent::SessionClosed {
        reason: Some("the provider closed".into()),
    }]);
    cx.run_until_seen(|v| {
        v.status("parent")
            .queued_messages
            .iter()
            .any(|m| m.text.contains("the provider closed"))
    });
    assert!(next_command(&fleet.lead.commands).is_err());
    fleet.state.cmd_ok(cx, Command::ShutdownAllAndFlush);

    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &test_store);
    cx.run_until_parked();
    assert_eq!(
        providers.count(),
        0,
        "the lead was cut off with its own turn"
    );
    state.cmd_ok(
        cx,
        Command::RestoreCutOff {
            session_ids: vec!["parent".into()],
        },
    );
    let lead = providers.started(cx, 0);
    lead.start_turn(cx, "restored");
    lead.play([completed_turn("restored")]);
    let (delivery_id, text) = lead.next_turn(cx);
    assert!(text.contains("the provider closed"), "{text}");
    lead.play([AgentEvent::TurnAccepted { delivery_id }]);
    state.open(cx, "parent");
    lead.fence(cx, "parent");
    state.cmd_ok(cx, Command::ShutdownAllAndFlush);

    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &test_store);
    state.open(cx, "parent");
    let status = cx.seen().status("parent");
    assert!(status.queued_messages.is_empty() && !status.preparing_turn);
    assert_eq!(providers.count(), 0);
}

#[test]
fn background_work_no_process_can_finish_ends_as_interrupted_on_load() {
    let backgrounded = |parent: Option<&str>| {
        let mut cmd = item::cmd("serve", "serve", ItemStatus::InProgress);
        cmd.parent_item_id = parent.map(Into::into);
        [
            ev::started(cmd),
            AgentEvent::ItemBackgrounded {
                item_id: "serve".into(),
                parent_item_id: parent.map(Into::into),
            },
        ]
    };
    let status = |view: &ClientView, id: &str| {
        view.timeline(id)
            .entries
            .iter()
            .find_map(|e| match &e.content {
                EntryContent::Item(ItemContent::CommandExecution { status, .. }) => Some(*status),
                _ => None,
            })
            .unwrap()
    };
    let test_store = TestStore::new("tcode-unowned-background-test");
    for id in ["cold", "live"] {
        stored_thread(
            &test_store,
            id,
            ProviderKind::ClaudeCode,
            &test_store.root().join(id),
            |_| {},
        );
    }
    {
        let cx = &mut TestAppContext::default();
        let (state, providers) = played_host(cx, &test_store);
        let cold = first_turn(&state, cx, &providers, "cold", 0);
        cold.play([ev::started(item::subagent(
            "research",
            None,
            "general",
            "Read the docs",
            ItemStatus::InProgress,
        ))]);
        cold.play(backgrounded(None));
        cold.play([completed_turn("turn")]);
        cx.run_until_seen(|v| has_record(v, "cold", is_turn_end));
    }

    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let live = first_turn(&state, cx, &providers, "live", 0);
    live.play([ev::started(item::subagent(
        "task",
        None,
        "general",
        "Serve the docs",
        ItemStatus::InProgress,
    ))]);
    live.play(backgrounded(Some("task")));
    live.play(backgrounded(None));
    let nested =
        |status| item::subagent("nested", Some("task"), "general", "Serve the API", status);
    live.play([ev::started(nested(ItemStatus::InProgress))]);
    live.play(backgrounded(Some("nested")));
    live.play([ev::completed(nested(ItemStatus::Completed))]);
    live.play([completed_turn("turn")]);
    cx.run_until_seen(|v| has_record(v, "live", is_turn_end));
    let mirror = cx.seen().mirror("task").unwrap().id.clone();
    let nested = cx.seen().mirror("nested").unwrap().id.clone();
    state.leave(cx, "live");

    state.open(cx, "cold");
    cx.run_until_seen(|v| status(v, "cold") == ItemStatus::Interrupted);
    assert!(matches!(
        &cx.seen().records("cold").last().unwrap().event,
        AgentEvent::ItemCompleted(ThreadItem {
            content: ItemContent::CommandExecution {
                status: ItemStatus::Interrupted,
                ..
            },
            ..
        })
    ));
    assert_eq!(
        item_status(cx.seen(), "cold", "research"),
        Some(ItemStatus::Interrupted)
    );
    state.open(cx, "live");
    state.open(cx, &mirror);
    state.open(cx, &nested);
    live.fence(cx, "live");
    assert_eq!(status(cx.seen(), "live"), ItemStatus::InProgress);
    assert_eq!(status(cx.seen(), &mirror), ItemStatus::InProgress);
    assert_eq!(status(cx.seen(), &nested), ItemStatus::InProgress);
}

#[test]
fn a_steer_lost_with_its_process_goes_back_on_the_queue() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-lost-steer-test");
    let fleet = Fleet::new(
        cx,
        &test_store,
        ProviderKind::ClaudeCode,
        &["child"],
        |_| {},
    );
    fleet.state.leave(cx, "parent");
    fleet.child("child").play([
        report_result_event("rep-1", "the report"),
        completed_turn("turn-1"),
    ]);
    let SessionCommand::Steer {
        request_id,
        text: report,
        ..
    } = fleet.lead.next_command(cx)
    else {
        panic!("callback did not steer");
    };
    assert!(report.contains("the report"));
    fleet.state.open(cx, "parent");
    assert!(cx.seen().timeline("parent").entries.iter().any(|e| matches!(
        &e.content,
        EntryContent::Steer { text, status: tcode_core::session::SteeringStatus::Pending, .. }
            if e.id == request_id && text.contains("thread child")
    )));
    fleet.lead.play([AgentEvent::SessionClosed {
        reason: Some("claude exited".into()),
    }]);
    cx.run_until_seen(|v| {
        has_record(v, "parent", |e| {
            matches!(e, AgentEvent::SessionClosed { .. })
        })
    });
    assert_eq!(
        cx.seen()
            .status("parent")
            .queued_messages
            .iter()
            .map(|m| &m.text)
            .collect::<Vec<_>>(),
        [&report]
    );
    fleet.state.leave(cx, "parent");
    fleet.state.open(cx, "parent");
    let resumed = fleet.providers.started(cx, 2);
    let (delivery_id, text) = resumed.next_turn(cx);
    assert_eq!(text, report);
    resumed.play([AgentEvent::TurnAccepted { delivery_id }]);
    cx.run_until_seen(|v| {
        v.records("parent").iter().any(|r| {
            r.origin == Some(MessageOrigin::Agent)
                && matches!(&r.event, AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::UserMessage { text, .. }, .. }) if *text == report)
        })
    });
}

#[test]
fn settings_restart_waits_for_the_running_turn() {
    use tcode_core::settings::EnvVar;
    for launch_environment in [false, true] {
        let cx = &mut TestAppContext::default();
        let store = TestStore::new("tcode-running-turn-restart-test");
        let mut settings = Settings::default();
        settings.profiles.insert(
            "endpoint".into(),
            ProviderProfile {
                kind: ProviderKind::Grok,
                settings: ProviderSettings {
                    env: vec![EnvVar {
                        name: "BASE_URL".into(),
                        value: "https://old.invalid".into(),
                        sensitive: false,
                    }],
                    ..Default::default()
                },
            },
        );
        SettingsStore::new(store.root().clone())
            .save(&settings)
            .unwrap();
        stored_thread(
            &store,
            "thread",
            ProviderKind::Grok,
            &store.root().join("thread"),
            |m| {
                m.model = Some("grok-4".into());
                if launch_environment {
                    m.profile_id = Some("endpoint".into());
                }
            },
        );
        let (state, providers) = played_host(cx, &store);
        let old = first_turn(&state, cx, &providers, "thread", 0);
        if launch_environment {
            assert!(
                old.options
                    .launch_env
                    .env
                    .contains(&("BASE_URL".into(), "https://old.invalid".into()))
            );
        }
        state.cmd_ok(
            cx,
            if launch_environment {
                Command::UpdateProfileSettings {
                    profile_id: "endpoint".into(),
                    patch: ProfileSettingsPatch::SetEnv(vec![EnvVar {
                        name: "BASE_URL".into(),
                        value: "https://new.invalid".into(),
                        sensitive: false,
                    }]),
                }
            } else {
                Command::SetActiveModel {
                    session_id: "thread".into(),
                    provider: ProviderKind::Grok,
                    model: Some("grok-5".into()),
                    profile_id: None,
                }
            },
        );
        state.send(cx, "thread", "continue after configuration change");
        assert!(next_command(&old.commands).is_err());
        providers.hold();
        old.play([completed_turn("turn")]);
        assert!(matches!(old.next_command(cx), SessionCommand::Shutdown));
        let current = providers.started(cx, 1);
        assert_eq!(cx.seen().status("thread").queued_messages.len(), 1);
        if launch_environment {
            assert!(
                current
                    .options
                    .launch_env
                    .env
                    .contains(&("BASE_URL".into(), "https://new.invalid".into()))
            );
            assert!(
                !current
                    .options
                    .launch_env
                    .env
                    .contains(&("BASE_URL".into(), "https://old.invalid".into()))
            );
        } else {
            assert_eq!(current.options.model.as_deref(), Some("grok-5"));
        }
        providers.let_go();
        assert_eq!(
            current.next_turn(cx).1,
            "continue after configuration change"
        );
        assert!(next_command(&old.commands).is_err());
    }
}

#[test]
fn calls_holding_back_a_steer_are_moved_to_the_background() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-steer-background-test");
    stored_thread(
        &test_store,
        "steered",
        ProviderKind::ClaudeCode,
        &test_store.root().join("steered"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.patch(cx, SettingsPatch::BackgroundCommandsOnSteer(true));
    let actor = first_turn(&state, cx, &providers, "steered", 0);
    let moved = |cx: &mut TestAppContext, id: &str| matches!(actor.next_command(cx), SessionCommand::MoveToBackground { item_id } if item_id == id);
    let build = |id: &str| ev::started(item::cmd(id, "cargo build", ItemStatus::InProgress));

    let explore = |id: &str| {
        ev::started(item::subagent(
            id,
            None,
            "Explore",
            "Find the caller",
            ItemStatus::InProgress,
        ))
    };

    actor.play([build("toolu-build"), explore("toolu-explore")]);
    actor.fence(cx, "steered");
    state.cmd_ok(
        cx,
        Command::Steer {
            session_id: "steered".into(),
            text: "build release instead".into(),
            attachment_paths: Vec::new(),
        },
    );
    let SessionCommand::Steer { request_id, .. } = actor.next_command(cx) else {
        panic!("steer goes out first");
    };
    assert!(moved(cx, "toolu-build"));
    assert!(moved(cx, "toolu-explore"));

    actor.play([build("toolu-test"), explore("toolu-review")]);
    actor.fence(cx, "steered");
    assert!(moved(cx, "toolu-test"));
    assert!(moved(cx, "toolu-review"));

    actor.play([
        AgentEvent::SteerAccepted { request_id },
        build("toolu-lint"),
    ]);
    actor.fence(cx, "steered");
    assert!(next_command(&actor.commands).is_err());
}

#[test]
fn a_thread_waiting_for_its_own_wake_keeps_its_process_and_stays_open_until_it_fired() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-scheduled-wake-test");
    stored_thread(
        &store,
        "thread",
        ProviderKind::ClaudeCode,
        &store.root().join("thread"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    state.patch(cx, SettingsPatch::AutoSettleAfterDays(Some(2.0)));
    let provider = first_turn(&state, cx, &providers, "thread", 0);
    let days = Duration::from_secs(3 * 86_400);
    provider.play([
        AgentEvent::SessionStarted {
            provider_session_id: "session".into(),
            resume: agent::ResumeCursor(serde_json::json!("session")),
            model: None,
        },
        AgentEvent::ScheduledWakes {
            wakes: vec![agent::ScheduledWake {
                id: "wake".into(),
                schedule: "0 9 * * *".into(),
                prompt: "Check the build".into(),
                recurring: false,
                next_at: Some((cx.now_secs() + days.as_secs()) * 1000),
                ends_with_process: true,
            }],
        },
        completed_turn("turn"),
    ]);
    provider.fence(cx, "thread");
    let wakes = cx.seen().activity("thread").unwrap().wakes.clone();
    assert_eq!(
        (wakes.harness, wakes.harness_at),
        (1, Some(cx.now_secs() + days.as_secs()))
    );

    cx.clock.advance(days);
    provider.fence(cx, "thread");
    assert!(next_command(&provider.commands).is_err());
    assert!(!cx.seen().session("thread").unwrap().is_settled());

    provider.play([
        AgentEvent::WokenOnSchedule {
            prompt: "Check the build".into(),
        },
        ev::turn_started("woken"),
    ]);
    cx.run_until_seen(|view| view.status("thread").running_turn.is_some());
    assert_eq!(cx.seen().timeline("thread").turns.len(), 2);
    assert!(cx.seen().records("thread").iter().any(|record| {
        matches!(&record.event, AgentEvent::ItemCompleted(item)
            if item.content == ItemContent::user("Check the build", Vec::new()))
            && record.origin == Some(MessageOrigin::Server)
            && record.delivery.as_ref().unwrap().how == DeliveryHow::Scheduled
    }));

    provider.play([
        AgentEvent::ScheduledWakes { wakes: Vec::new() },
        completed_turn("woken"),
    ]);
    provider.fence(cx, "thread");
    cx.clock.advance(RESIDENT_IDLE_GRACE);
    assert!(matches!(
        provider.next_command(cx),
        SessionCommand::Shutdown
    ));
}

use super::*;

#[test]
fn profile_switch_within_one_provider_requires_a_relay() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-profile-relay-test");
    stored_thread(
        &test_store,
        "profile-relay",
        ProviderKind::ClaudeCode,
        &test_store.root().join("thread"),
        |m| m.model = Some("claude-opus-5".into()),
    );
    for (ts, ev) in [ev::user("user-1", "hello"), completed_turn("turn-1")]
        .iter()
        .enumerate()
    {
        test_store
            .append_event("profile-relay", ts as u64, ev)
            .unwrap();
    }
    let (state, _providers) = played_host(cx, &test_store);
    state.open(cx, "profile-relay");
    let choose = |cx: &mut TestAppContext, model: &str, profile_id: Option<&str>| {
        state
            .set_model(
                cx,
                "profile-relay",
                ProviderKind::ClaudeCode,
                Some(model),
                profile_id,
            )
            .unwrap();
    };
    choose(cx, "kimi-k3", Some("kimi"));
    let status = cx.seen().status("profile-relay");
    assert_eq!(status.requested_profile_id.as_deref(), Some("kimi"));
    assert_eq!(status.requested_model.as_deref(), Some("kimi-k3"));
    assert_eq!(
        status.relay_confirmation,
        Some(("Claude Code".into(), "kimi".into()))
    );

    choose(cx, "claude-opus-5", None);
    let status = cx.seen().status("profile-relay");
    assert_eq!(status.requested_profile_id, None);
    assert!(status.relay_confirmation.is_none());
}

#[test]
fn a_provider_switch_awaiting_its_relay_survives_a_restart() {
    let test_store = TestStore::new("tcode-relay-restart-test");
    stored_thread(
        &test_store,
        "switched",
        ProviderKind::Antigravity,
        &test_store.root().join("thread"),
        |m| {
            m.model = Some("gemini-4-neon".into());
            m.resume_cursor = Some(native("agy-1"));
        },
    );
    for (ts, ev) in [ev::user("user-1", "hello"), completed_turn("turn-1")]
        .iter()
        .enumerate()
    {
        test_store.append_event("switched", ts as u64, ev).unwrap();
    }
    let relay = Some(("Antigravity".to_owned(), "Claude Code".to_owned()));
    {
        let cx = &mut TestAppContext::default();
        let (state, _providers) = played_host(cx, &test_store);
        state.open(cx, "switched");
        cx.run_until(|state| !state.timeline_loads.contains_key("switched"));
        assert!(cx.seen().status("switched").side_questions);
        state
            .set_model(
                cx,
                "switched",
                ProviderKind::ClaudeCode,
                Some("claude-opus-5"),
                None,
            )
            .unwrap();
        assert_eq!(cx.seen().status("switched").relay_confirmation, relay);
        assert!(!cx.seen().status("switched").side_questions);
        cx.run_until_parked();
    }

    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &test_store);
    state.open(cx, "switched");
    cx.run_until(|state| !state.timeline_loads.contains_key("switched"));
    assert_eq!(cx.seen().status("switched").relay_confirmation, relay);
    assert!(!cx.seen().status("switched").side_questions);
    state.cmd_ok(
        cx,
        Command::ConfirmRelayAndSend {
            session_id: "switched".into(),
            text: "go on".into(),
            attachment_paths: Vec::new(),
        },
    );
    let claude = providers.started(cx, 0);
    assert_eq!(claude.options.resume, None);
    let (delivery_id, text) = claude.next_turn(cx);
    assert!(!cx.seen().status("switched").side_questions);
    claude.play([AgentEvent::TurnAccepted { delivery_id }]);
    cx.run_until_seen(|view| view.status("switched").side_questions);
    assert!(
        text.starts_with(tcode_core::relay::RELAY_PREAMBLE) && text.contains("hello"),
        "{text}"
    );
}

#[test]
fn provider_switch_mid_turn_relays_the_partial_answer() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-mid-turn-relay-test");
    stored_thread(
        &test_store,
        "mid-turn-relay",
        ProviderKind::Codex,
        &test_store.root().join("thread"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.open(cx, "mid-turn-relay");
    state.send(cx, "mid-turn-relay", "compare them");
    let codex = providers.started(cx, 0);
    codex.start_turn(cx, "codex-turn");
    codex.play([ev::started(item::assistant(
        "assistant-1",
        "They differ in",
    ))]);
    codex.fence(cx, "mid-turn-relay");
    state.cmd_ok(
        cx,
        Command::ScheduleTurn {
            session_id: "mid-turn-relay".into(),
            text: "check the logs".into(),
            attachment_paths: Vec::new(),
            due: tcode_protocol::TurnDue::AfterSecs(0),
        },
    );
    state
        .set_model(
            cx,
            "mid-turn-relay",
            ProviderKind::ClaudeCode,
            Some("claude-opus-5-5"),
            None,
        )
        .unwrap();
    let queued = |cx: &TestAppContext| {
        cx.seen()
            .status("mid-turn-relay")
            .queued_messages
            .iter()
            .map(|m| m.text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        cx.seen().status("mid-turn-relay").relay_confirmation,
        Some(("Codex".into(), "Claude Code".into()))
    );
    assert_eq!(queued(cx), ["check the logs"]);

    providers.hold();
    state.cmd_ok(
        cx,
        Command::ConfirmRelayAndSend {
            session_id: "mid-turn-relay".into(),
            text: "now review it".into(),
            attachment_paths: Vec::new(),
        },
    );
    cx.run_until_seen(|v| {
        v.timeline("mid-turn-relay")
            .entries
            .iter()
            .any(|e| matches!(e.content, EntryContent::ProviderRelay { .. }))
    });
    assert_eq!(queued(cx), ["now review it", "check the logs"]);
    let timeline = cx.seen().timeline("mid-turn-relay");
    assert_eq!(timeline.turns[0].status, Some(TurnStatus::Interrupted));
    let relay = timeline
        .entries
        .iter()
        .find(|e| matches!(e.content, EntryContent::ProviderRelay { .. }))
        .unwrap();
    assert_eq!(relay.turn, 1);
    let prompt = extract!(&relay.content, EntryContent::ProviderRelay { prompt, .. } => prompt.clone().unwrap());
    assert!(
        prompt.contains("They differ in")
            && prompt.contains("still running when the conversation was handed over")
    );
    providers.let_go();
    let claude = providers.started(cx, 1);
    assert_eq!(claude.provider, ProviderKind::ClaudeCode);
    let (delivery_id, handoff) = claude.next_turn(cx);
    assert_eq!(handoff, prompt);
    claude.play([
        AgentEvent::TurnAccepted { delivery_id },
        ev::turn_started("claude-turn"),
        completed_turn("claude-turn"),
    ]);
    assert_eq!(claude.next_turn(cx).1, "check the logs");
}

#[test]
fn a_fork_through_a_turn_before_a_handoff_is_of_the_session_that_ran_it() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-fork-before-handoff");
    let (state, providers) = handed_over(cx, &test_store);
    for (n, (turn, checkpoint, point)) in [
        (
            0,
            "codex-1",
            agent::ForkPoint::Before {
                checkpoint_id: "codex-2".into(),
            },
        ),
        (1, "codex-2", agent::ForkPoint::Tail),
    ]
    .into_iter()
    .enumerate()
    {
        let cmd = serde_json::from_value(serde_json::json!({
            "type": "fork_thread",
            "content": { "id": HANDED, "at": { "turn": turn, "checkpoint_id": checkpoint } },
        }))
        .unwrap();
        let CommandResponse::SessionId(Some(fork)) = state.cmd_ok(cx, cmd) else {
            panic!("turn {turn} forks");
        };
        state.open(cx, &fork);
        cx.run_until_seen(|v| v.timeline(&fork).turns.len() == turn + 1);
        assert!(cx.seen().status(&fork).relay_confirmation.is_none());
        state.send(cx, &fork, "go on");
        let codex = providers.started(cx, 2 + n);
        assert_eq!(codex.provider, ProviderKind::Codex);
        assert_eq!(codex.options.model.as_deref(), Some("gpt-5"));
        assert_eq!(codex.options.resume, Some(native("codex-native")));
        assert_eq!(codex.options.fork, Some(point));
        assert!(codex.options.option_selections.contains(&codex_effort()));
        assert_eq!(codex.next_turn(cx).1, "go on");
    }
}

#[test]
fn a_rewind_to_a_message_before_a_handoff_is_made_by_the_harness_that_ran_it() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-rewind-before-handoff");
    let (state, providers) = handed_over(cx, &test_store);

    rewind_handed(&state, cx, 1);
    let codex = providers.started(cx, 2);
    assert_eq!(codex.provider, ProviderKind::Codex);
    assert_eq!(codex.options.resume, Some(native("codex-native")));
    assert_eq!(codex.options.fork, None);
    assert!(matches!(
        codex.next_command(cx),
        SessionCommand::Rewind { checkpoint_id, mode: RewindMode::Conversation, last_message } if checkpoint_id == "codex-2" && last_message.as_deref() == Some("codex-2")
    ));
    codex.play([AgentEvent::RewindFailed {
        checkpoint_id: "codex-2".into(),
        mode: RewindMode::Conversation,
        failure: agent::RewindFailure::new(agent::RewindFailureReason::TargetNotFound, None),
    }]);
    cx.run_until_seen(|v| {
        v.timeline(HANDED)
            .entries
            .iter()
            .any(|e| matches!(e.content, EntryContent::RewindFailed { .. }))
    });
    assert!(has_relay(cx));
    cx.run_until_seen(|v| v.status(HANDED).provider == ProviderKind::ClaudeCode);
    assert_eq!(
        backend(cx),
        (ProviderKind::ClaudeCode, Some("claude-opus-5-5".into()))
    );
    state.send(cx, HANDED, "fourth");
    let claude = providers.started(cx, 3);
    assert_eq!(claude.provider, ProviderKind::ClaudeCode);
    assert_eq!(claude.options.resume, Some(native("claude-native")));
    claude.start_turn(cx, "claude-2-turn");
    claude.play([completed_turn("claude-2-turn")]);
    claude.fence(cx, HANDED);

    rewind_handed(&state, cx, 1);
    let codex = providers.started(cx, 4);
    assert_eq!(codex.options.resume, Some(native("codex-native")));
    assert!(codex.options.option_selections.contains(&codex_effort()));
    codex.next_command(cx);
    codex.play([AgentEvent::RewindCompleted {
        checkpoint_id: "codex-2".into(),
        mode: RewindMode::Conversation,
        prefill: Some("second".into()),
        prefill_attachments: Vec::new(),
        later_history: agent::LaterHistory::Truncated,
        files: None,
        incomplete: None,
        undo_token: None,
    }]);
    cx.run_until_seen(|v| {
        v.timeline(HANDED)
            .entries
            .iter()
            .any(|e| matches!(e.content, EntryContent::Rewound(_)))
    });
    assert!(!has_relay(cx));
    cx.run_until_seen(|v| v.status(HANDED).provider == ProviderKind::Codex);
    assert_eq!(backend(cx), (ProviderKind::Codex, Some("gpt-5".into())));
    assert!(cx.seen().status(HANDED).relay_confirmation.is_none());
}

#[test]
fn a_rewind_to_the_message_a_handoff_carried_returns_to_the_session_it_left() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-rewind-handoff");
    let (state, providers) = handed_over(cx, &test_store);

    rewind_handed(&state, cx, 2);
    cx.run_until_seen(|v| {
        v.timeline(HANDED)
            .entries
            .iter()
            .any(|e| matches!(e.content, EntryContent::Rewound(_)))
    });
    assert!(!has_relay(cx));
    cx.run_until_seen(|v| v.status(HANDED).provider == ProviderKind::Codex);
    assert_eq!(backend(cx), (ProviderKind::Codex, Some("gpt-5".into())));
    let records = cx.seen().records(HANDED);
    assert!(
        records
            .iter()
            .any(|r| matches!(r.event, AgentEvent::RelayUndone { .. }))
    );
    assert!(
        !records
            .iter()
            .any(|r| matches!(r.event, AgentEvent::RewindCompleted { .. }))
    );

    state.send(cx, HANDED, "third again");
    let codex = providers.started(cx, 2);
    assert_eq!(codex.provider, ProviderKind::Codex);
    assert_eq!(codex.options.resume, Some(native("codex-native")));
    assert_eq!(codex.options.fork, None);
    assert!(codex.options.option_selections.contains(&codex_effort()));
    assert_eq!(codex.next_turn(cx).1, "third again");
}

#[test]
fn moved_thread_continues_in_the_new_project_with_a_handoff() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-move-session-test");
    let quick = test_store.root().join("quick");
    let demo = test_store.root().join("demo");
    std::fs::create_dir_all(&quick).unwrap();
    std::fs::create_dir_all(demo.join("app")).unwrap();
    let quick_project = Project::from_root(quick.clone());
    test_store.upsert_project(&quick_project).unwrap();
    stored_thread(
        &test_store,
        "worktree-thread",
        ProviderKind::ClaudeCode,
        &quick,
        |w| {
            w.project_id = Some(quick_project.id.clone());
            w.worktree = Some(WorktreeInfo {
                root_project_path: quick.clone(),
                base: "main".into(),
                branch: "tcode/worktree-thread".into(),
            });
        },
    );
    let (state, providers) = played_host(cx, &test_store);

    let session_id = extract!(
        state.cmd_ok(
            cx,
            Command::StartDraft {
                project_id: quick_project.id,
                cwd: quick.clone(),
            },
        ),
        CommandResponse::SessionId(Some(session_id)) => session_id
    );
    state.subscribe(cx, Topic::Index);
    state.open(cx, &session_id);
    state.send(cx, &session_id, "let's start the demo");
    let p0 = providers.started(cx, 0);
    let (delivery_id, _) = p0.next_turn(cx);
    p0.play([
        AgentEvent::SessionStarted {
            provider_session_id: "native-1".into(),
            resume: agent::ResumeCursor(serde_json::json!("native-1")),
            model: None,
        },
        AgentEvent::TurnAccepted { delivery_id },
        ev::turn_started("turn-1"),
        ev::assistant("assistant-1", "The demo will be a static site."),
    ]);
    cx.run_until_seen(|v| v.status(&session_id).running_turn.is_some());

    let demo_id = extract!(
        state.cmd_ok(cx, Command::CreateProject { root: demo.clone() }),
        CommandResponse::ProjectId(Some(demo_id)) => demo_id
    );
    let move_to_demo = || Command::MoveSession {
        session_id: session_id.clone(),
        project_id: demo_id.clone(),
        cwd: Some(PathBuf::from("app")),
    };
    assert_eq!(state.cmd_err_code(cx, move_to_demo()), "thread_busy");
    p0.play([completed_turn("turn-1")]);
    cx.run_until_seen(|v| v.status(&session_id).running_turn.is_none());
    let worktree_move = Command::MoveSession {
        session_id: "worktree-thread".into(),
        project_id: demo_id.clone(),
        cwd: None,
    };
    assert_eq!(state.cmd_err_code(cx, worktree_move), "worktree_session");

    state.cmd_ok(cx, move_to_demo());
    let meta = cx.seen().session(&session_id).unwrap();
    assert_eq!(meta.project_id.as_deref(), Some(demo_id.as_str()));
    assert_eq!((&meta.cwd, &meta.resume_cursor), (&demo.join("app"), &None));
    cx.run_until_parked();
    drop(state);

    let cx = &mut TestAppContext::default();
    let state = cx.new_entity({
        let mut s = TestClientState::new((*test_store).clone());
        s.set_provider_launcher(providers.launcher());
        s
    });
    state.subscribe(cx, Topic::Index);
    let meta = cx.seen().session(&session_id).unwrap();
    assert_eq!(meta.project_id.as_deref(), Some(demo_id.as_str()));
    assert_eq!(meta.cwd, demo.join("app"));
    state.open(cx, &session_id);
    state.send(cx, &session_id, "what did we decide?");
    let p1 = providers.started(cx, 1);
    let (_, text) = p1.next_turn(cx);
    assert_eq!(p1.options.cwd, demo.join("app"));
    assert_eq!(p1.options.resume, None);
    assert!(
        text.starts_with(tcode_core::relay::RELAY_PREAMBLE),
        "{text}"
    );
    assert!(
        text.contains("let's start the demo") && text.contains("The demo will be a static site."),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "moved from `{}` to `{}`",
            quick.display(),
            demo.join("app").display()
        )),
        "{text}"
    );
    assert!(
        text.ends_with("what did we decide?\n</new-user-message>"),
        "{text}"
    );
    cx.run_until_seen(|v| v.session(&session_id).unwrap().moved_from.is_none());
    let relay = cx
        .seen()
        .timeline(&session_id)
        .entries
        .iter()
        .find_map(|e| match &e.content {
            EntryContent::ProviderRelay {
                prompt, moved_from, ..
            } => Some((prompt.clone(), moved_from.clone())),
            _ => None,
        })
        .expect("handoff shown");
    assert_eq!(relay, (Some(text), Some(quick)));
}

#[test]
fn a_moved_threads_handoff_waits_for_its_log() {
    let test_store = TestStore::new("tcode-handoff-waits-for-log");
    let quick = test_store.root().join("quick");
    let demo = test_store.root().join("demo");
    std::fs::create_dir_all(&quick).unwrap();
    stored_thread(
        &test_store,
        "thread",
        ProviderKind::ClaudeCode,
        &demo,
        |m| m.moved_from = Some(quick.clone()),
    );
    for (ts, ev) in [
        ev::turn_started("turn-1"),
        ev::assistant("assistant-1", "The demo will be a static site."),
        completed_turn("turn-1"),
    ]
    .iter()
    .enumerate()
    {
        test_store.append_event("thread", ts as u64, ev).unwrap();
    }
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    assert_eq!(
        cx.seen().session("thread").unwrap().moved_from,
        Some(quick.clone())
    );
    state.deliver(
        cx,
        1,
        tcode_protocol::ClientPayload::Subscribe(Subscription::new(Topic::SessionStatus {
            session_id: "thread".into(),
        })),
    );
    state.dispatch_command(
        cx,
        2,
        Command::SendTurn {
            session_id: "thread".into(),
            text: "what did we decide?".into(),
            attachment_paths: Vec::new(),
        },
    );
    let (_, text) = providers.started(cx, 0).next_turn(cx);
    assert!(
        text.starts_with(tcode_core::relay::RELAY_PREAMBLE),
        "{text}"
    );
    assert!(text.contains("The demo will be a static site."), "{text}");
    assert!(
        text.contains(&format!(
            "moved from `{}` to `{}`",
            quick.display(),
            demo.display()
        )),
        "{text}"
    );
    assert!(
        text.ends_with("what did we decide?\n</new-user-message>"),
        "{text}"
    );
    cx.run_until_seen(|v| v.session("thread").unwrap().moved_from.is_none());
}

#[test]
fn a_moved_thread_keeps_a_native_session_that_can_move() {
    let test_store = TestStore::new("tcode-native-move");
    let (quick, demo) = (
        test_store.root().join("quick"),
        test_store.root().join("demo"),
    );
    std::fs::create_dir_all(&quick).unwrap();
    std::fs::create_dir_all(&demo).unwrap();
    let (quick_project, demo_project) = (
        Project::from_root(quick.clone()),
        Project::from_root(demo.clone()),
    );
    test_store.upsert_project(&quick_project).unwrap();
    test_store.upsert_project(&demo_project).unwrap();
    let native = agent::ResumeCursor(serde_json::json!({"session_id": "native-1"}));
    stored_thread(&test_store, "thread", ProviderKind::OpenCode, &quick, |m| {
        m.project_id = Some(quick_project.id.clone());
        m.resume_cursor = Some(native.clone());
    });
    for (ts, ev) in [
        ev::turn_started("turn-1"),
        ev::assistant("assistant-1", "The demo will be a static site."),
        completed_turn("turn-1"),
    ]
    .iter()
    .enumerate()
    {
        test_store.append_event("thread", ts as u64, ev).unwrap();
    }
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &test_store);
    let move_to = |p: &Project| Command::MoveSession {
        session_id: "thread".into(),
        project_id: p.id.clone(),
        cwd: None,
    };
    let send = |text: &str| Command::SendTurn {
        session_id: "thread".into(),
        text: text.into(),
        attachment_paths: Vec::new(),
    };

    state.subscribe(cx, Topic::Index);
    state.cmd_ok(cx, move_to(&demo_project));
    assert_eq!(
        cx.seen().session("thread").unwrap().resume_cursor,
        Some(native.clone())
    );
    state.open(cx, "thread");
    state.cmd_ok(cx, send("what did we decide?"));
    let provider = providers.started(cx, 0);
    let (delivery_id, text) = provider.next_turn(cx);
    assert_eq!(provider.options.cwd, demo);
    assert_eq!(provider.options.resume, Some(native.clone()));
    assert_eq!(text, "what did we decide?");
    provider.play([
        AgentEvent::SessionStarted {
            provider_session_id: "native-1".into(),
            resume: native,
            model: None,
        },
        AgentEvent::TurnAccepted { delivery_id },
        ev::turn_started("turn-2"),
        completed_turn("turn-2"),
    ]);
    cx.run_until_seen(|v| {
        let s = v.status("thread");
        v.timeline("thread").turns.len() == 2
            && s.running_turn.is_none()
            && s.delivery_in_flight.is_none()
    });

    state.cmd_ok(cx, move_to(&quick_project));
    state.cmd_ok(cx, send("and now?"));
    cx.run_until(|_| !provider.commands.is_empty());
    let moved = next_command(&provider.commands);
    assert!(
        matches!(&moved, Ok(SessionCommand::MoveTo { cwd }) if *cwd == quick),
        "{moved:?}"
    );
    let (delivery_id, text) = provider.next_turn(cx);
    assert_eq!(text, "and now?");

    let elsewhere = test_store.root().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    provider.play([
        AgentEvent::SessionMoved {
            from: demo.clone(),
            to: quick.clone(),
            parent_item_id: None,
        },
        AgentEvent::TurnAccepted { delivery_id },
        ev::turn_started("turn-3"),
        AgentEvent::SessionMoved {
            from: quick.clone(),
            to: elsewhere.clone(),
            parent_item_id: None,
        },
        completed_turn("turn-3"),
    ]);
    cx.run_until_seen(|v| {
        let s = v.status("thread");
        v.timeline("thread").turns.len() == 3
            && s.running_turn.is_none()
            && s.delivery_in_flight.is_none()
    });
    state.cmd_ok(cx, send("go on"));
    assert_eq!(provider.next_turn(cx).1, "go on");
    assert_eq!(providers.count(), 1);
    let meta = cx.seen().session("thread").unwrap();
    assert_eq!((&meta.cwd, &meta.moved_from), (&elsewhere, &None));
    let moves: Vec<_> = cx
        .seen()
        .timeline("thread")
        .entries
        .iter()
        .filter_map(|e| match &e.content {
            EntryContent::SessionMoved { from, to } => Some((from.clone(), to.clone())),
            EntryContent::ProviderRelay { .. } => panic!("native move is no handoff"),
            _ => None,
        })
        .collect();
    assert_eq!(
        moves,
        [
            (quick.clone(), demo.clone()),
            (demo, quick.clone()),
            (quick, elsewhere)
        ]
    );
}

#[test]
fn a_subagents_claude_worktree_belongs_to_the_thread_and_goes_with_it() {
    use agent::{WorktreeAnswer, WorktreeRequest};
    let test_store = TestStore::new("tcode-claude-subagent-worktree");
    let repo = test_store.root().join("repo");
    init_git_repo(&repo);
    let project = Project::from_root(repo.clone());
    test_store.upsert_project(&project).unwrap();
    stored_thread(
        &test_store,
        "thread",
        ProviderKind::ClaudeCode,
        &repo,
        |m| m.project_id = Some(project.id),
    );
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    state.open(cx, "thread");
    state.cmd_ok(
        cx,
        Command::SendTurn {
            session_id: "thread".into(),
            text: "isolate a subagent".into(),
            attachment_paths: Vec::new(),
        },
    );
    let provider = providers.started(cx, 0);
    let (delivery_id, _) = provider.next_turn(cx);
    provider.play([
        AgentEvent::TurnAccepted { delivery_id },
        ev::turn_started("turn-1"),
        ev::started(item::subagent(
            "toolu_agent",
            None,
            "general-purpose",
            "Print working directory",
            ItemStatus::InProgress,
        )),
        AgentEvent::WorktreeRequested {
            request_id: "hook-1".into(),
            request: WorktreeRequest::Create {
                cwd: repo.clone(),
                name: "agent-a955ec08a6e37c75e".into(),
            },
        },
    ]);
    let WorktreeAnswer::Ready { path: worktree, .. } = provider.next_worktree_answer(cx).1 else {
        panic!("expected Ready");
    };
    provider.play([AgentEvent::SessionMoved {
        from: repo.clone(),
        to: worktree.clone(),
        parent_item_id: Some("toolu_agent".into()),
    }]);
    cx.run_until_seen(|v| {
        v.sessions()
            .any(|m| m.native_subagent.is_some() && m.cwd == worktree)
    });
    let thread = cx.seen().session("thread").unwrap();
    assert_eq!((&thread.cwd, thread.other_worktrees.len()), (&repo, 1));

    state.dispatch_command(
        cx,
        2,
        Command::DeleteSession {
            session_id: "thread".into(),
            remove_worktree: true,
        },
    );
    cx.run_until(|_| !worktree.exists());
}

#[test]
fn switching_accounts_carries_the_native_session() {
    let cx = &mut TestAppContext::default();
    let switch = AccountSwitch::new(cx, "tcode-account-transfer", true);
    assert_eq!(
        switch.launched(cx, 0),
        (Some(switch.default_home.clone()), None)
    );

    switch.send(cx, "draft the notes").unwrap();
    let p0 = switch.providers.started(cx, 0);
    let (delivery_id, _) = p0.next_turn(cx);
    switch.select(cx, Some("proxy")).unwrap();
    assert_eq!(
        switch.send(cx, "ship it").unwrap_err().code,
        "relay_confirmation_required"
    );
    switch.select(cx, Some("work")).unwrap();
    switch.run_turn(cx, &p0, delivery_id, "Notes drafted.");
    assert!(matches!(
        p0.commands.try_recv(),
        Err(smol::channel::TryRecvError::Empty)
    ));
    switch.send(cx, "ship it").unwrap();
    let p1 = switch.providers.started(cx, 1);
    let (delivery_id, text) = p1.next_turn(cx);
    assert_eq!(text, "ship it");
    assert!(matches!(
        next_command(&p0.commands),
        Ok(SessionCommand::Shutdown)
    ));
    assert_eq!(
        switch.launched(cx, 1),
        (Some(switch.work_home.clone()), native_session())
    );
    let read = |home: &Path, path: &str| std::fs::read_to_string(home.join(path)).ok();
    let project = format!("projects/{CLI_PROJECT_DIR}");
    for path in [
        format!("{project}/native-1.jsonl"),
        format!("{project}/native-1/subagents/agent-a.jsonl"),
        format!("{project}/native-1/subagents/agent-a.meta.json"),
        format!("{project}/native-1/tool-results/toolu_1.txt"),
        "file-history/native-1/9c1e@v1".into(),
        "tasks/native-1/1.json".into(),
        "session-env/native-1/sessionstart-hook-0.sh".into(),
        "todos/native-1-agent-native-1.json".into(),
        "todos/native-1-agent-a.json".into(),
        "plans/quiet-release-plan.md".into(),
        "plans/quiet-release-plan-agent-a.md".into(),
    ] {
        assert!(read(&switch.work_home, &path).is_some(), "{path}");
        assert_eq!(
            read(&switch.work_home, &path),
            read(&switch.default_home, &path)
        );
    }
    for path in [
        format!("{project}/other-session.jsonl"),
        "tasks/other-session/1.json".into(),
        "todos/other-session-agent-other-session.json".into(),
        "plans/other-plan.md".into(),
    ] {
        assert_eq!(read(&switch.work_home, &path), None, "{path}");
    }
    std::fs::write(
        switch.work_home.join(format!("{project}/native-1.jsonl")),
        "{\"turn\":1}\n{\"turn\":2}\n",
    )
    .unwrap();
    switch.run_turn(cx, &p1, delivery_id, "Tagged.");

    switch.select(cx, None).unwrap();
    switch.send(cx, "and the changelog").unwrap();
    assert_eq!(
        switch.providers.started(cx, 2).next_turn(cx).1,
        "and the changelog"
    );
    assert_eq!(
        switch.launched(cx, 2),
        (Some(switch.default_home.clone()), native_session())
    );
    assert_eq!(
        read(&switch.default_home, &format!("{project}/native-1.jsonl")).as_deref(),
        Some("{\"turn\":1}\n{\"turn\":2}\n")
    );
    assert!(switch.relays().is_empty());
}

#[test]
fn an_account_switch_relays_when_the_session_cannot_be_copied() {
    let cx = &mut TestAppContext::default();
    let switch = AccountSwitch::new(cx, "tcode-account-transfer-missing", false);
    switch.select(cx, Some("work")).unwrap();
    switch.send(cx, "ship it").unwrap();
    let text = switch.providers.started(cx, 1).next_turn(cx).1;
    assert_eq!(
        switch.launched(cx, 1),
        (Some(switch.work_home.clone()), None)
    );
    assert!(
        text.starts_with(tcode_core::relay::RELAY_PREAMBLE)
            && text.contains("Tag v1 on Friday.")
            && text.ends_with("ship it\n</new-user-message>"),
        "{text}"
    );
    assert_eq!(switch.relays(), [Some(text)]);
}

#[test]
fn an_account_switch_relays_when_the_copy_does_not_resume() {
    let cx = &mut TestAppContext::default();
    let switch = AccountSwitch::new(cx, "tcode-account-transfer-unresumed", true);
    switch.select(cx, Some("work")).unwrap();
    switch.send(cx, "ship it").unwrap();
    let p1 = switch.providers.started(cx, 1);
    let (delivery_id, _) = p1.next_turn(cx);
    assert_eq!(
        switch.launched(cx, 1),
        (Some(switch.work_home.clone()), native_session())
    );
    p1.play([
        AgentEvent::TurnAccepted { delivery_id },
        AgentEvent::SessionClosed {
            reason: Some("No conversation found with session ID: native-1".into()),
        },
    ]);
    let session_id = switch.session_id.clone();
    cx.run_until(|s| {
        s.resident(&session_id)
            .is_some_and(|r| matches!(r.runtime, Runtime::Idle))
    });

    switch.send(cx, "try again").unwrap();
    let text = switch.providers.started(cx, 2).next_turn(cx).1;
    assert_eq!(
        switch.launched(cx, 2),
        (Some(switch.work_home.clone()), None)
    );
    assert!(
        text.starts_with(tcode_core::relay::RELAY_PREAMBLE)
            && text.contains("ship it")
            && text.ends_with("try again\n</new-user-message>"),
        "{text}"
    );
    assert_eq!(switch.relays(), [Some(text)]);
}

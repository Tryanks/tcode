use super::*;

#[test]
fn compaction_waits_for_the_running_turn() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-compact-data");
    stored_thread(
        &test_store,
        "thread",
        ProviderKind::ClaudeCode,
        &test_store.root().join("thread"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    let provider = first_turn(&state, cx, &providers, "thread", 0);
    let compact = || Command::CompactContext {
        session_id: "thread".into(),
    };
    let clear = || Command::ClearGoal {
        session_id: "thread".into(),
    };
    assert!(state.command(cx, compact()).is_err());
    assert!(state.command(cx, clear()).is_err());
    assert!(next_command(&provider.commands).is_err());

    provider.play([completed_turn("turn")]);
    cx.run_until_seen(|v| v.status("thread").running_turn.is_none());
    state.cmd_ok(cx, compact());
    assert!(matches!(provider.next_command(cx), SessionCommand::Compact));
    state.cmd_ok(cx, clear());
    assert!(matches!(
        provider.next_command(cx),
        SessionCommand::ClearGoal
    ));
    state.cmd_ok(
        cx,
        Command::UpdateProfileSettings {
            profile_id: "claude".into(),
            patch: ProfileSettingsPatch::SetEnv(vec![tcode_core::settings::EnvVar {
                name: "BASE_URL".into(),
                value: "https://compaction.invalid".into(),
                sensitive: false,
            }]),
        },
    );
    state.cmd_ok(cx, compact());
    assert!(matches!(
        provider.next_command(cx),
        SessionCommand::Shutdown
    ));
    let restarted = providers.started(cx, 1);
    assert!(matches!(
        restarted.next_command(cx),
        SessionCommand::Compact
    ));
    assert!(
        restarted
            .options
            .launch_env
            .env
            .contains(&("BASE_URL".into(), "https://compaction.invalid".into()))
    );
    assert!(next_command(&provider.commands).is_err());
}

#[test]
fn stop_then_new_thread_keeps_the_first_message_visible() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-t3-data");
    let cwd = test_store.root().join("project");
    let project = tcode_core::project::Project::from_root(cwd.clone());
    test_store.upsert_project(&project).unwrap();
    stored_thread(&test_store, "a", ProviderKind::ClaudeCode, &cwd, |m| {
        m.project_id = Some(project.id.clone());
        m.updated_at = 100;
    });
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let a = first_turn(&state, cx, &providers, "a", 0);
    state.cmd_ok(
        cx,
        Command::Interrupt {
            session_id: "a".into(),
        },
    );
    assert!(matches!(a.next_command(cx), SessionCommand::Interrupt));
    a.play([
        AgentEvent::Error {
            message: "Request was aborted\nwith a second line the toast never showed".into(),
            fatal: false,
        },
        turn_completed("turn", TurnStatus::Interrupted),
    ]);
    cx.run_until_seen(|v| has_record(v, "a", is_turn_end));

    let CommandResponse::SessionId(Some(b)) = state.cmd_ok(
        cx,
        Command::StartDraft {
            project_id: project.id,
            cwd,
        },
    ) else {
        panic!("a new thread");
    };
    assert_ne!(b, "a");
    state.open(cx, &b);
    cx.clock.advance(Duration::from_secs(60));
    let accepted_at = cx.now_secs();
    let before = cx.seen().session(&b).unwrap().updated_at;
    state.send(cx, &b, "second message");
    let second = providers.started(cx, 1);
    let (delivery_id, _) = second.next_turn(cx);
    assert_eq!(cx.seen().session(&b).unwrap().updated_at, before);
    second.play([AgentEvent::TurnAccepted { delivery_id }]);
    cx.run_until_seen(|v| {
        !v.timeline(&b).entries.is_empty() && v.session(&b).unwrap().updated_at == accepted_at
    });
    assert_eq!(
        test_store
            .load_index()
            .unwrap()
            .into_iter()
            .find(|m| m.id == b)
            .unwrap()
            .updated_at,
        accepted_at
    );
    let timeline = cx.seen().timeline(&b);
    let users: Vec<&str> = timeline
        .entries
        .iter()
        .filter_map(|e| match &e.content {
            EntryContent::Item(ItemContent::UserMessage { text, .. }) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(users, ["second message"]);
    assert!(timeline.entries[0].turn < timeline.turns.len());
    assert!(
        !timeline
            .entries
            .iter()
            .any(|e| matches!(e.content, EntryContent::Error { .. }))
    );
    let replayed = Timeline::fold_events(test_store.read_events(&b).unwrap());
    assert!(replayed.entries.iter().any(|e| matches!(
        &e.content,
        EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "second message"
    )));
}

#[test]
fn submitted_queue_head_cannot_leak_delivery_after_turn_completion() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-submitted-drop-data");
    stored_thread(
        &test_store,
        "thread",
        ProviderKind::ClaudeCode,
        &test_store.root().join("thread"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    state.open(cx, "thread");
    state.send(cx, "thread", "finish this task");
    let provider = providers.started(cx, 0);
    let (delivery_id, _) = provider.next_turn(cx);
    let _ = state.command(
        cx,
        Command::DropQueued {
            session_id: "thread".into(),
            id: delivery_id,
        },
    );
    provider.play([
        AgentEvent::TurnAccepted { delivery_id },
        ev::turn_started("turn-1"),
        completed_turn("turn-1"),
    ]);
    cx.run_until_seen(|v| has_record(v, "thread", is_turn_end));
    let running = |cx: &TestAppContext| cx.seen().activity("thread").unwrap().turn_running;
    assert!(!running(cx));
    state.leave(cx, "thread");
    assert!(!running(cx));
    state.open(cx, "thread");
    state.leave(cx, "thread");
    assert!(
        !running(cx),
        "completed delivery became Working after reparking"
    );
}

#[test]
fn event_stream_end_closes_only_its_own_live_provider_in_any_residency() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-stream-ownership");
    let cases = [(false, true), (false, false), (true, true), (true, false)];
    for (parked, current) in cases {
        let id = format!("session-{parked}-{current}");
        stored_thread(
            &store,
            &id,
            ProviderKind::ClaudeCode,
            &store.root().join(&id),
            |m| {
                m.model = Some("claude-opus-4-8".into());
            },
        );
    }
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let mut launches = 0;
    for (parked, current) in cases {
        let id = format!("session-{parked}-{current}");
        let id = id.as_str();
        let mut provider = first_turn(&state, cx, &providers, id, launches);
        launches += 1;
        let ending = if current {
            provider.clone()
        } else {
            state.cmd_ok(
                cx,
                Command::SetActiveModel {
                    session_id: id.into(),
                    provider: ProviderKind::ClaudeCode,
                    model: Some("claude-sonnet-4-6".into()),
                    profile_id: None,
                },
            );
            state.send(cx, id, "on the new model");
            provider.play([completed_turn("turn")]);
            assert!(matches!(
                provider.next_command(cx),
                SessionCommand::ApplySettings { .. }
            ));
            provider.play([AgentEvent::SettingsApplied { applied: false }]);
            assert!(matches!(
                provider.next_command(cx),
                SessionCommand::Shutdown
            ));
            let old = provider;
            provider = providers.started(cx, launches);
            launches += 1;
            provider.start_turn(cx, "new");
            cx.run_until_seen(|v| v.status(id).running_turn.is_some());
            old
        };
        provider.play([AgentEvent::BackgroundTasksChanged { count: 2 }]);
        provider.fence(cx, id);
        if parked {
            state.leave(cx, id);
        }
        ending.end_stream();
        if current {
            cx.run_until_seen(|v| !v.activity(id).unwrap().turn_running);
        } else {
            state.open(cx, id);
            provider.fence(cx, id);
            assert!(cx.seen().activity(id).unwrap().turn_running);
        }
        let closes = store
            .read_events(id)
            .unwrap()
            .iter()
            .filter(|s| matches!(s.event, AgentEvent::SessionClosed { .. }))
            .count();
        assert_eq!(closes, usize::from(current), "parked={parked}");
    }
}

#[test]
fn a_threads_activity_reads_the_same_viewed_or_parked() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-working-location-test");
    for id in [
        "idle",
        "turn",
        "delivery",
        "queued",
        "background",
        "stale-timeline",
    ] {
        stored_thread(
            &test_store,
            id,
            ProviderKind::ClaudeCode,
            &test_store.root().join(id),
            |_| {},
        );
    }
    for (ts, event) in [
        ev::turn_started("stale"),
        ev::started(item::reasoning("thought", "")),
    ]
    .into_iter()
    .enumerate()
    {
        test_store
            .append_event("stale-timeline", ts as u64, &event)
            .unwrap();
    }
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let mut launches = 0;
    for (id, working, background) in [
        ("idle", false, false),
        ("turn", true, false),
        ("delivery", true, true),
        ("queued", true, false),
        ("background", false, true),
        ("stale-timeline", false, false),
    ] {
        match id {
            "stale-timeline" => state.open(cx, id),
            "queued" => {
                providers.hold();
                state.open(cx, id);
                state.send(cx, id, "waiting");
                providers.started(cx, launches);
                launches += 1;
            }
            _ => {
                let provider = first_turn(&state, cx, &providers, id, launches);
                launches += 1;
                match id {
                    "turn" => {}
                    "delivery" => {
                        provider.play([
                            AgentEvent::BackgroundTasksChanged { count: 1 },
                            completed_turn("turn"),
                        ]);
                        cx.run_until_seen(|v| v.status(id).running_turn.is_none());
                        state.send(cx, id, "being taken");
                        provider.next_turn(cx);
                    }
                    "background" => provider.play([
                        AgentEvent::BackgroundTasksChanged { count: 1 },
                        completed_turn("turn"),
                    ]),
                    _ => provider.play([completed_turn("turn")]),
                }
                provider.fence(cx, id);
            }
        }
        let read = |cx: &TestAppContext| {
            let a = cx.seen().activity(id).unwrap();
            (a.working, a.background.tasks > 0)
        };
        assert_eq!(read(cx), (working, background), "{id}");
        if id == "stale-timeline" {
            assert_eq!(cx.seen().activity(id).unwrap().latest_activity, None);
        }
        assert_eq!(cx.seen().status(id).activity.working, working, "{id}");
        state.leave(cx, id);
        assert_eq!(read(cx), (working, background), "{id} parked");
        providers.let_go();
    }
}

#[test]
fn a_running_grandchild_keeps_every_ancestor_running_an_agent() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-waiting-child-test");
    for (id, parent) in [
        ("parent", None),
        ("child", Some("parent")),
        ("grandchild", Some("child")),
    ] {
        stored_thread(
            &test_store,
            id,
            ProviderKind::ClaudeCode,
            &test_store.root().join(id),
            |m| {
                m.parent_session_id = parent.map(Into::into);
            },
        );
    }
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    first_turn(&state, cx, &providers, "grandchild", 0);
    state.leave(cx, "grandchild");
    state.open(cx, "parent");
    let act = |id: &str| cx.seen().activity(id).unwrap().clone();
    assert!(act("parent").background.agents == 1 && !act("parent").working);
    assert!(act("child").background.agents == 1 && !act("child").working);
    assert!(act("grandchild").background.is_idle() && act("grandchild").working);
}

#[test]
fn switching_threads_parks_a_working_session_instead_of_killing_it() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-park-data");
    stored_thread(
        &test_store,
        "a",
        ProviderKind::ClaudeCode,
        &test_store.root().join("a"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let a = first_turn(&state, cx, &providers, "a", 0);
    state.send(cx, "a", "queued follow-up");

    state.leave(cx, "a");
    assert!(
        next_command(&a.commands).is_err(),
        "switching threads must not shut down working session"
    );
    assert!(cx.seen().activity("a").unwrap().turn_running);

    a.play([
        ev::assistant("bg-1", "Migration step 1 done."),
        completed_turn("turn"),
    ]);
    let (delivery_id, text) = a.next_turn(cx);
    assert_eq!(text, "queued follow-up");
    a.play([AgentEvent::TurnAccepted { delivery_id }]);
    cx.run_until_seen(|v| v.activity("a").unwrap().turn_running);

    state.open(cx, "a");
    let timeline = cx.seen().timeline("a");
    assert!(timeline.entries.iter().any(|e| matches!(
        &e.content,
        EntryContent::Item(ItemContent::AssistantMessage { text, .. }) if text == "Migration step 1 done."
    )));
    assert!(timeline.entries.iter().any(|e| matches!(
        &e.content,
        EntryContent::Item(ItemContent::UserMessage { text, .. }) if text == "queued follow-up"
    )));
    a.play([completed_turn("turn-2")]);
    cx.run_until_seen(|v| !v.activity("a").unwrap().turn_running);
}

#[test]
fn failed_provider_start_keeps_the_queued_message() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-t3f-data");
    let cwd = test_store.root().join("project");
    stored_thread(
        &test_store,
        "thread",
        ProviderKind::ClaudeCode,
        &cwd,
        |_| {},
    );
    let mut settings = Settings::default();
    settings.provider_mut(ProviderKind::ClaudeCode).display_name = Some("work".into());
    SettingsStore::new(test_store.root().clone())
        .save(&settings)
        .unwrap();
    let (state, providers) = played_host(cx, &test_store);
    providers.refuse_in(&cwd, "the harness would not start".into());
    state.open(cx, "thread");
    state.send(cx, "thread", "do not lose me");
    cx.run_until_seen(|v| {
        v.timeline("thread")
            .entries
            .iter()
            .any(|e| matches!(e.content, EntryContent::ProviderStartError { .. }))
    });
    assert_eq!(
        cx.seen()
            .status("thread")
            .queued_messages
            .first()
            .map(|m| m.text.as_str()),
        Some("do not lose me")
    );
    assert!(cx.seen().notifications().iter().any(|n| matches!(
        n,
        RuntimeEvent::Error(RuntimeError::ProviderStart { harness, .. }) if harness == "Claude Code (work)"
    )));
}

#[test]
fn a_message_after_a_restart_mid_turn_runs_a_turn_of_its_own() {
    a_message_after_its_process_went_mid_turn_runs_a_turn_of_its_own(true);
}

#[test]
fn a_message_after_the_process_exits_mid_turn_runs_a_turn_of_its_own() {
    a_message_after_its_process_went_mid_turn_runs_a_turn_of_its_own(false);
}

#[test]
fn a_message_for_a_thread_no_client_has_opened_starts_its_turn() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-message-unopened-test");
    stored_thread(
        &test_store,
        "thread",
        ProviderKind::Codex,
        &test_store.root().join("thread"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.send(cx, "thread", "Go");
    assert_eq!(providers.started(cx, 0).next_turn(cx).1, "Go");
}

fn antigravity_thread(cx: &mut TestAppContext, prefix: &str) -> (TestStore, TestEntity, Providers) {
    let store = TestStore::new(prefix);
    let cwd = store.root().join("thread");
    stored_thread(&store, "thread", ProviderKind::Antigravity, &cwd, |_| {});
    let (state, providers) = played_host(cx, &store);
    (store, state, providers)
}

fn waits_for_models(view: &ClientView) -> bool {
    has_record(view, "thread", |event| {
        matches!(event, AgentEvent::RequestRetry { .. })
    })
}

#[test]
fn a_message_waits_for_the_harness_to_load_its_models_and_is_then_sent() {
    let cx = &mut TestAppContext::default();
    let (_store, state, providers) = antigravity_thread(cx, "tcode-models-wait-test");
    providers.load_models(false);
    state.open(cx, "thread");
    state.send(cx, "thread", "Go");
    cx.run_until_seen(waits_for_models);
    for attempt in 2..=4 {
        cx.clock.advance(Duration::from_secs(30));
        cx.run_until(|s| {
            providers.count() > 0 || s.resident("thread").unwrap().models_waited == attempt
        });
    }
    assert_eq!(providers.count(), 0);

    providers.load_models(true);
    cx.clock.advance(Duration::from_secs(30));
    assert_eq!(providers.started(cx, 0).next_turn(cx).1, "Go");
    let told = cx
        .seen()
        .records("thread")
        .iter()
        .filter(|record| matches!(record.event, AgentEvent::RequestRetry { .. }));
    assert_eq!(told.count(), 1);
}

#[test]
fn stop_ends_the_wait_for_models() {
    let cx = &mut TestAppContext::default();
    let (_store, state, providers) = antigravity_thread(cx, "tcode-models-stop-test");
    providers.load_models(false);
    state.open(cx, "thread");
    state.send(cx, "thread", "Go");
    cx.run_until_seen(waits_for_models);
    state.cmd_ok(cx, tcode_protocol::test_support::cmd::interrupt("thread"));

    providers.load_models(true);
    cx.clock.advance(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(providers.count(), 0);
    state.send(cx, "thread", "Again");
    assert_eq!(providers.started(cx, 0).next_turn(cx).1, "Again");
}

#[test]
fn a_turn_that_lost_its_models_continues_in_a_new_process_but_not_forever() {
    let cx = &mut TestAppContext::default();
    let (_store, state, providers) = antigravity_thread(cx, "tcode-models-lost-test");
    let lose = |played: &Played, turn: &str, progressed: bool| {
        played.play([
            AgentEvent::ModelsLost { progressed },
            AgentEvent::TurnCompleted {
                turn_id: turn.into(),
                status: TurnStatus::Failed,
                usage: None,
            },
        ]);
    };
    let first = first_turn(&state, cx, &providers, "thread", 0);
    lose(&first, "turn", true);

    let second = providers.started(cx, 1);
    let (delivery_id, text) = second.next_turn(cx);
    assert_eq!(text, tcode_core::session::models_lost_prompt());
    second.play([
        AgentEvent::TurnAccepted { delivery_id },
        ev::turn_started("continued"),
    ]);
    lose(&second, "continued", false);
    cx.run_until_seen(|view| {
        has_record(
            view,
            "thread",
            |event| matches!(event, AgentEvent::TurnCompleted { turn_id, .. } if turn_id == "continued"),
        )
    });
    cx.run_until_parked();
    assert_eq!(providers.count(), 2);

    state.send(cx, "thread", "Once more");
    assert_eq!(providers.started(cx, 2).next_turn(cx).1, "Once more");
}

#[test]
fn a_suggested_prompt_stands_until_the_next_turn_begins() {
    let cx = &mut TestAppContext::default();
    let (_store, state, _providers, played) =
        played_thread(cx, "prompt-suggestion", "thread", ProviderKind::ClaudeCode);
    let suggest = |text: &str| AgentEvent::PromptSuggested {
        suggestion: text.into(),
    };
    let suggested = |view: &ClientView| view.status("thread").prompt_suggestion.clone();

    played.play([completed_turn("turn"), suggest("run the tests")]);
    cx.run_until_seen(|view| suggested(view).is_some());
    assert_eq!(suggested(cx.seen()).as_deref(), Some("run the tests"));

    state.patch(cx, SettingsPatch::PromptSuggestions(false));
    cx.run_until_seen(|view| suggested(view).is_none());
    state.patch(cx, SettingsPatch::PromptSuggestions(true));
    cx.run_until_seen(|view| suggested(view).is_some());

    state.send(cx, "thread", "Go on");
    played.start_turn(cx, "next");
    played.play([suggest("too late")]);
    played.fence(cx, "thread");
    assert_eq!(suggested(cx.seen()), None);
}

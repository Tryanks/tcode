use super::*;

#[test]
fn archive_and_unarchive_apply_exact_timestamp_cascades() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-archive-cascade-test");
    let root = test_store.root().clone();
    let store = (*test_store).clone();
    for (id, parent) in [
        ("parent", None),
        ("child", Some("parent")),
        ("grandchild", Some("child")),
    ] {
        stored_thread(&test_store, id, ProviderKind::Codex, &root, |m| {
            m.parent_session_id = parent.map(str::to_string);
        });
    }
    let state = cx.new_entity(TestClientState::new(store.clone()));

    state.update(cx, |s, cx| {
        s.archive_session("parent", cx);
        let archived_at = s
            .sessions
            .iter()
            .find(|m| m.id == "parent")
            .unwrap()
            .archived_at
            .unwrap();
        assert!(
            s.sessions
                .iter()
                .all(|m| m.archived_at == Some(archived_at))
        );
        let gc = s
            .sessions
            .iter_mut()
            .find(|m| m.id == "grandchild")
            .unwrap();
        gc.archived_at = Some(archived_at + 1);
        let gc = gc.clone();
        s.persist_meta(&gc, cx);

        s.unarchive_session("parent", cx);
        let at = |id: &str| s.sessions.iter().find(|m| m.id == id).unwrap().archived_at;
        assert_eq!(at("parent"), None);
        assert_eq!(at("child"), None);
        assert_eq!(at("grandchild"), Some(archived_at + 1));
    });
    cx.run_until_parked();
    let persisted = store.load_index().unwrap();
    assert!(
        persisted
            .iter()
            .find(|m| m.id == "grandchild")
            .unwrap()
            .archived_at
            .is_some()
    );
    assert!(
        persisted
            .iter()
            .filter(|m| m.id != "grandchild")
            .all(|m| m.archived_at.is_none())
    );
}

#[test]
fn deleting_a_thread_deletes_every_descendant_in_one_command() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-delete-cascade-test");
    let root = test_store.root().clone();
    for (id, parent) in [
        ("parent", None),
        ("child", Some("parent")),
        ("grandchild", Some("child")),
        ("other", None),
    ] {
        stored_thread(
            &test_store,
            id,
            ProviderKind::Codex,
            &root.join("project"),
            |m| {
                m.parent_session_id = parent.map(str::to_string);
                if id == "child" {
                    m.archived_at = Some(1);
                }
            },
        );
        test_store
            .append_event(id, 1, &AgentEvent::Warning { message: id.into() })
            .unwrap();
    }
    let (state, providers) = played_host(cx, &test_store);
    let grandchild = first_turn(&state, cx, &providers, "grandchild", 0);
    grandchild.play([completed_turn("turn")]);
    cx.run_until_seen(|v| has_record(v, "grandchild", is_turn_end));
    state.leave(cx, "grandchild");

    state.cmd_ok(
        cx,
        Command::DeleteSession {
            session_id: "parent".into(),
            remove_worktree: false,
        },
    );
    assert!(matches!(
        grandchild.next_command(cx),
        SessionCommand::Shutdown
    ));
    state.update(cx, |s, _| s.close_store().unwrap());

    let cx = &mut TestAppContext::default();
    let reopened = SessionStore::open_at(root).unwrap();
    let (state, _providers) = played_host(cx, &reopened);
    state.subscribe(cx, Topic::Index);
    assert_eq!(
        cx.seen()
            .sessions()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["other"]
    );
    let QueryResponse::ArchivedSessions(archived) = state
        .query(cx, tcode_protocol::Query::ArchivedSessions)
        .unwrap()
    else {
        panic!("host lists archived threads");
    };
    assert!(archived.sessions.is_empty());
    for id in ["parent", "child", "grandchild"] {
        assert!(reopened.read_event_log(id).unwrap().is_empty(), "{id}");
    }
    assert!(!reopened.read_event_log("other").unwrap().is_empty());
}

#[test]
fn title_regeneration_uses_stored_history_and_preserves_intervening_changes() {
    let cases = [
        (
            "generated",
            "Improve QR Sharing",
            TurnStatus::Completed,
            None,
            Some("Improve QR Sharing"),
        ),
        (
            "cached",
            "Improve QR Sharing",
            TurnStatus::Completed,
            None,
            Some("Improve QR Sharing"),
        ),
        (
            "renamed",
            "Improve QR Sharing",
            TurnStatus::Completed,
            None,
            Some("My title"),
        ),
        (
            "deleted",
            "Improve QR Sharing",
            TurnStatus::Completed,
            None,
            None,
        ),
        ("failed", "", TurnStatus::Failed, None, Some("Old title")),
        (
            "formatted",
            "  **Title: Fix sidebar rename.**  ",
            TurnStatus::Completed,
            None,
            Some("Fix sidebar rename"),
        ),
        (
            "chinese",
            "# 「标题：为对话生成简洁标题。」",
            TurnStatus::Completed,
            None,
            Some("为对话生成简洁标题"),
        ),
        (
            "empty",
            "  ` `  ",
            TurnStatus::Completed,
            None,
            Some("Old title"),
        ),
        (
            "bounded",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            TurnStatus::Completed,
            None,
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa…"),
        ),
        (
            "zero-output",
            "Provider diagnostic",
            TurnStatus::Completed,
            Some(0),
            Some("Old title"),
        ),
        (
            "positive-output",
            "A real title",
            TurnStatus::Completed,
            Some(4),
            Some("A real title"),
        ),
        (
            "failed-turn",
            "Provider diagnostic",
            TurnStatus::Failed,
            None,
            Some("Old title"),
        ),
    ];
    let store = TestStore::new("tcode-regenerate-title");
    let mut settings = Settings::default();
    settings.title_generation = Some(tcode_core::settings::TitleGenerationSettings {
        provider: ProviderKind::Codex,
        model: "title-model".into(),
        profile_id: Some("titles".into()),
    });
    settings.profiles.insert(
        "titles".into(),
        ProviderProfile {
            kind: ProviderKind::Codex,
            settings: ProviderSettings {
                env: vec![tcode_core::settings::EnvVar {
                    name: "BASE_URL".into(),
                    value: "https://titles.invalid".into(),
                    sensitive: false,
                }],
                ..Default::default()
            },
        },
    );
    SettingsStore::new(store.root().clone())
        .save(&settings)
        .unwrap();
    let image = store.root().join("qr.png");
    fs::write(&image, [1, 2, 3]).unwrap();
    let ids = cases.map(|_| {
        let mut meta = SessionMeta::new(ProviderKind::Codex, store.root().clone(), None);
        meta.title = "Old title".into();
        meta.updated_at = 123;
        store.upsert_meta(&meta).unwrap();
        let user = ev::completed(ThreadItem::new(
            "user",
            ItemContent::UserMessage {
                text: "Improve QR sharing".into(),
                attachments: vec![image.to_string_lossy().into_owned()],
            },
        ));
        for ev in [
            user,
            ev::assistant("assistant", "The QR link expires too soon"),
        ] {
            store.append_event(&meta.id, 1, &ev).unwrap();
        }
        meta.id
    });
    let cx = &mut TestAppContext::default();
    let providers = Providers::default();
    let state = cx.new_entity({
        let mut s = TestClientState::new((*store).clone());
        s.ai_title_generation_enabled = true;
        s.set_provider_launcher(providers.launcher());
        s
    });
    state.subscribe(cx, Topic::Index);
    cx.drain_outgoing();
    let account_thread = ids[0].clone();
    let mut launches = 0;
    for ((outcome, raw_title, status, output_tokens, expected), id) in cases.into_iter().zip(ids) {
        if outcome == "cached" {
            state.open(cx, &id);
            state.send(cx, &id, "Include link expiration");
            providers.started(cx, launches).start_turn(cx, "turn");
            launches += 1;
            cx.run_until_seen(|v| v.status(&id).running_turn.is_some());
            cx.drain_outgoing();
        }
        let updated_at = cx.seen().session(&id).unwrap().updated_at;
        for req in [1, 2] {
            state.dispatch_command(
                cx,
                req,
                Command::RegenerateSessionTitle {
                    session_id: id.clone(),
                },
            );
        }
        let scripted = providers.started(cx, launches);
        launches += 1;
        if outcome == "generated" {
            assert!(
                scripted
                    .options
                    .launch_env
                    .env
                    .contains(&("BASE_URL".into(), "https://titles.invalid".into()))
            );
        }
        let SessionCommand::SendTurn {
            text: prompt,
            attachments,
            ..
        } = cx.run_until_recv(&scripted.commands)
        else {
            panic!("expected title request");
        };
        assert_eq!(
            (attachments.len(), attachments[0].data_base64.as_str()),
            (1, "AQID")
        );
        cx.run_until_parked();
        assert!(
            scripted.commands.try_recv().is_err() && providers.count() == launches,
            "duplicate requests coalesce"
        );
        assert!(prompt.contains("Old title"));
        let context: String =
            serde_json::from_str(prompt.split_once("Conversation JSON: ").unwrap().1).unwrap();
        let mut expected_context = "USER:\nImprove QR sharing\n[Attachments: qr.png]\n\nASSISTANT:\nThe QR link expires too soon".to_string();
        if outcome == "cached" {
            expected_context.push_str("\n\nUSER:\nInclude link expiration");
        }
        assert_eq!(context, expected_context);
        assert!(cx.drain_outgoing().iter().any(|m| matches!(
            m,
            HostMessage::Event(EventEnvelope { event: ServerEvent::IndexSummaryReplaced(s), .. })
                if s.title_generating.contains(&id)
        )));

        match outcome {
            "renamed" => state.dispatch_command(
                cx,
                3,
                Command::RenameSession {
                    session_id: id.clone(),
                    title: "My title".into(),
                },
            ),
            "deleted" => state.dispatch_command(
                cx,
                3,
                Command::DeleteSession {
                    session_id: id.clone(),
                    remove_worktree: false,
                },
            ),
            _ => {}
        }
        if outcome == "failed" {
            scripted
                .events
                .try_send(AgentEvent::Error {
                    message: "unavailable".into(),
                    fatal: true,
                })
                .unwrap();
        } else {
            scripted
                .events
                .try_send(ev::assistant("title", raw_title))
                .unwrap();
            scripted
                .events
                .try_send(AgentEvent::TurnCompleted {
                    turn_id: "title-turn".into(),
                    status,
                    usage: output_tokens.map(|output_tokens| agent::TokenUsage {
                        output_tokens: Some(output_tokens),
                        ..Default::default()
                    }),
                })
                .unwrap();
        }
        scripted
            .events
            .try_send(AgentEvent::SessionClosed { reason: None })
            .unwrap();
        cx.run_until_seen(|v| !v.title_generating(&id));
        let shown = cx.seen().session(&id);
        assert_eq!(shown.map(|m| m.title.as_str()), expected, "{outcome}");
        let persisted = store.load_index().unwrap().into_iter().find(|m| m.id == id);
        assert_eq!(persisted.as_ref().map(|m| m.title.as_str()), expected);
        if !matches!(outcome, "renamed" | "deleted") {
            assert_eq!(shown.unwrap().updated_at, updated_at, "{outcome}");
            assert_eq!(persisted.unwrap().updated_at, updated_at, "{outcome}");
        }
        let sent = cx.drain_outgoing();
        if outcome == "failed" {
            assert!(sent.iter().any(|m| matches!(
                m,
                HostMessage::Event(EventEnvelope {
                    event: ServerEvent::Runtime(RuntimeEvent::Error(
                        RuntimeError::TitleGenerationFailed
                    )),
                    ..
                })
            )));
        }
        assert!(matches!(
            scripted.commands.try_recv(),
            Ok(SessionCommand::Shutdown)
        ));
        assert!(scripted.commands.try_recv().is_err(), "{outcome}");
    }
    for deleted in [false, true] {
        providers.hold();
        let regen = || Command::RegenerateSessionTitle {
            session_id: account_thread.clone(),
        };
        state.cmd_ok(cx, regen());
        let starting = providers.started(cx, launches);
        launches += 1;
        state.cmd_ok(
            cx,
            if deleted {
                Command::DeleteProfile {
                    profile_id: "titles".into(),
                }
            } else {
                Command::UpdateProfileSettings {
                    profile_id: "titles".into(),
                    patch: ProfileSettingsPatch::SetEnabled { enabled: false },
                }
            },
        );
        assert_eq!(
            state.cmd_err_code(cx, regen()),
            if deleted {
                "unknown_profile"
            } else {
                "provider_disabled"
            }
        );
        providers.let_go();
        assert!(matches!(
            starting.next_command(cx),
            SessionCommand::Shutdown
        ));
        cx.run_until_seen(|v| !v.title_generating(&account_thread));
        assert!(starting.commands.try_recv().is_err());
        assert_eq!(
            cx.seen().session(&account_thread).unwrap().title,
            "Improve QR Sharing"
        );
        assert!(cx.drain_outgoing().iter().any(|m| matches!(
            m,
            HostMessage::Event(EventEnvelope {
                event: ServerEvent::Runtime(RuntimeEvent::Error(RuntimeError::External(_))),
                ..
            })
        )));
        if !deleted {
            state.cmd_ok(
                cx,
                Command::UpdateProfileSettings {
                    profile_id: "titles".into(),
                    patch: ProfileSettingsPatch::SetEnabled { enabled: true },
                },
            );
        }
    }
}

#[test]
fn a_thread_with_no_title_model_chosen_is_named_on_its_own_account() {
    let store = TestStore::new("tcode-own-account-title");
    let mut settings = Settings::default();
    settings
        .provider_mut(ProviderKind::ClaudeCode)
        .custom_models = vec!["claude-haiku-5-5".into()];
    SettingsStore::new(store.root().clone())
        .save(&settings)
        .unwrap();
    let threads = [
        (
            ProviderKind::ClaudeCode,
            "claude-opus-5-5",
            "claude-haiku-5-5",
        ),
        (
            ProviderKind::Pi,
            "anthropic/claude-opus-5-5",
            "anthropic/claude-opus-5-5",
        ),
    ]
    .map(|(provider, model, names)| {
        let meta = SessionMeta::new(provider, store.root().clone(), Some(model.into()));
        store.upsert_meta(&meta).unwrap();
        store
            .append_event(&meta.id, 1, &ev::user("user", "Improve QR sharing"))
            .unwrap();
        (meta.id, provider, names)
    });
    let cx = &mut TestAppContext::default();
    let providers = Providers::default();
    let state = cx.new_entity({
        let mut s = TestClientState::new((*store).clone());
        s.ai_title_generation_enabled = true;
        s.set_provider_launcher(providers.launcher());
        s
    });
    for (launch, (id, provider, names)) in threads.into_iter().enumerate() {
        state.dispatch_command(
            cx,
            launch as u64 + 1,
            Command::RegenerateSessionTitle { session_id: id },
        );
        let scripted = providers.started(cx, launch);
        assert_eq!(
            (scripted.provider, scripted.options.model.as_deref()),
            (provider, Some(names))
        );
    }
}

#[test]
fn title_regeneration_rejects_empty_history_without_calling_the_provider() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-empty-title");
    let meta = SessionMeta::new(ProviderKind::Codex, store.root().clone(), None);
    let id = meta.id.clone();
    store.upsert_meta(&meta).unwrap();
    let scripted = scripted_provider(ProviderKind::Codex);
    let state = cx.new_entity({
        let mut s = TestClientState::new((*store).clone());
        s.ai_title_generation_enabled = true;
        s.set_provider_launcher(scripted.launcher);
        s
    });
    state.dispatch_command(
        cx,
        1,
        Command::RegenerateSessionTitle {
            session_id: id.clone(),
        },
    );
    cx.run_until(|s| !s.index_snapshot().summary.title_generating.contains(&id));
    assert!(scripted.commands.try_recv().is_err());
    state.read(|s| {
        assert!(!s.index_snapshot().summary.title_generating.contains(&id));
        assert_eq!(s.sessions[0].title, meta.title);
    });
    assert!(cx.drain_outgoing().iter().any(|m| matches!(
        m,
        HostMessage::Event(EventEnvelope {
            event: ServerEvent::Runtime(RuntimeEvent::Error(RuntimeError::TitleGenerationEmpty)),
            ..
        })
    )));
}

#[test]
fn title_regeneration_context_keeps_the_original_goal_and_recent_messages() {
    let first = format!("Original QR sharing goal {}", "界".repeat(3_000));
    let timeline = Timeline::fold_events([
        ev::completed(ThreadItem::new(
            "first",
            ItemContent::UserMessage {
                text: first,
                attachments: vec!["/images/first.png".into()],
            },
        )),
        ev::completed(item::reasoning("reasoning", "private reasoning")),
        ev::completed(item::cmd_done(
            "command",
            "cargo test",
            "tool output",
            Some(0),
        )),
        ev::assistant("middle", &"intermediate details ".repeat(1_000)),
        ev::completed(ThreadItem::new(
            "latest",
            ItemContent::UserMessage {
                text: "Focus on QR expiration".into(),
                attachments: (1..=4).map(|i| format!("/images/recent-{i}.png")).collect(),
            },
        )),
        ev::assistant("answer", "Make shared QR links last longer"),
    ]);
    let (context, images) = title_regeneration_context(&timeline);
    assert!(context.starts_with("USER:\nOriginal QR sharing goal"));
    assert!(context.contains("USER:\nFocus on QR expiration"));
    assert!(context.ends_with("ASSISTANT:\nMake shared QR links last longer"));
    assert!(!context.contains("private reasoning") && !context.contains("tool output"));
    assert_eq!(
        images,
        [
            "/images/first.png",
            "/images/recent-4.png",
            "/images/recent-3.png",
            "/images/recent-2.png"
        ]
        .map(PathBuf::from)
    );
}

#[test]
fn fork_thread_clones_timeline_and_provider_cursor() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-fork-test");
    let root = test_store.root().clone();
    let cursor = |s: &str| Some(agent::ResumeCursor(serde_json::json!({"thread_id": s})));
    let source = stored_thread(
        &test_store,
        "source",
        ProviderKind::Codex,
        &root.join("source-worktree"),
        |s| {
            s.model = Some("gpt-5.4".into());
            s.title = "Investigate parser".into();
            s.resume_cursor = cursor("native-source");
            s.worktree = Some(WorktreeInfo {
                root_project_path: root.join("project"),
                base: "main".into(),
                branch: "tcode/source".into(),
            });
            tcode_core::pull_request::link_pull_request(
                &mut s.pull_requests,
                tcode_core::pull_request::PullRequestKey::new("github.com", "sample/project", 1),
                "https://github.com/sample/project/pull/1".into(),
                tcode_core::pull_request::PullRequestSource::Manual,
                1,
                true,
            );
        },
    );
    test_store
        .append_event("source", 1, &ev::turn_started("turn-1"))
        .unwrap();
    let empty_source = stored_thread(
        &test_store,
        "empty-source",
        ProviderKind::Codex,
        &root.join("empty-source"),
        |m| {
            m.model = Some("gpt-5.4".into());
            m.title = "Native conversation without local events".into();
            m.resume_cursor = cursor("native-empty-source");
        },
    );
    stored_thread(
        &test_store,
        "busy",
        ProviderKind::Codex,
        &root.join("busy"),
        |m| m.resume_cursor = cursor("native-busy"),
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let fork_of = |cx: &mut TestAppContext, id: &str| {
        state.command(
            cx,
            Command::ForkThread {
                id: id.into(),
                at: None,
            },
        )
    };
    assert_eq!(
        cx.seen().activity("source").unwrap().fork,
        ForkAvailability::Available
    );

    let busy = first_turn(&state, cx, &providers, "busy", 0);
    cx.run_until_seen(|v| v.activity("busy").unwrap().fork == ForkAvailability::Running);
    assert!(fork_of(cx, "busy").is_err());
    busy.play([
        AgentEvent::BackgroundTasksChanged { count: 1 },
        completed_turn("turn"),
    ]);
    cx.run_until_seen(|v| v.activity("busy").unwrap().fork == ForkAvailability::Available);

    let CommandResponse::SessionId(Some(fork_id)) = fork_of(cx, "source").unwrap() else {
        panic!("source forks");
    };
    state.open(cx, &fork_id);
    cx.run_until_seen(|v| v.records(&fork_id).len() == 3);
    let fork = cx.seen().session(&fork_id).unwrap().clone();
    assert_eq!(fork.pending_fork, Some(agent::ForkPoint::Tail));
    assert!(fork.pull_requests.is_empty());
    assert_eq!(
        fork.resume_cursor.as_ref().unwrap().0["thread_id"],
        "native-source"
    );
    assert_eq!((&fork.cwd, &fork.worktree), (&source.cwd, &None));
    assert!(cx.seen().worktree_shared("source"));
    assert!(!cx.seen().timeline(&fork_id).turn_running);
    let records = cx.seen().records(&fork_id).to_vec();
    assert!(matches!(records[0].event, AgentEvent::TurnStarted { .. }));
    assert!(matches!(records[1].event, AgentEvent::CheckpointsCleared));
    assert!(matches!(
        records[2].event,
        AgentEvent::TurnCompleted {
            status: TurnStatus::Interrupted,
            ..
        }
    ));

    let CommandResponse::SessionId(Some(fork_id)) = fork_of(cx, "empty-source").unwrap() else {
        panic!("empty source forks");
    };
    state.open(cx, &fork_id);
    let fork = cx.seen().session(&fork_id).unwrap().clone();
    assert_eq!(fork.pending_fork, Some(agent::ForkPoint::Tail));
    assert_eq!(
        fork.title,
        "Native conversation without local events (fork)"
    );
    assert_eq!(
        (fork.cwd, fork.model, fork.resume_cursor),
        (
            empty_source.cwd,
            empty_source.model,
            empty_source.resume_cursor
        )
    );
    assert!(cx.seen().timeline(&fork_id).turns.is_empty());
    assert!(
        matches!(cx.seen().records(&fork_id), [r] if matches!(r.event, AgentEvent::CheckpointsCleared))
    );
    assert!(
        test_store
            .read_event_log("empty-source")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn store_writer_flush_persists_ordered_events_metadata_and_secrets_for_reopening() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-writer-reopen");
    stored_thread(
        &test_store,
        "thread",
        ProviderKind::Codex,
        &test_store.root().join("thread"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    let provider = first_turn(&state, cx, &providers, "thread", 0);
    state.cmd_ok(
        cx,
        Command::RenameSession {
            session_id: "thread".into(),
            title: "persisted by writer".into(),
        },
    );
    provider.play([persisted_assistant_event("first")]);
    provider.fence(cx, "thread");
    state.cmd_ok(
        cx,
        Command::SetProfileSecret {
            profile_id: Settings::builtin_profile_id(ProviderKind::ClaudeCode).into(),
            name: "ANTHROPIC_API_KEY".into(),
            value: Some("writer-secret".into()),
        },
    );
    provider.play(
        std::iter::once(persisted_assistant_event("second"))
            .chain((0..600).map(|i| persisted_assistant_event(&format!("bulk {i}")))),
    );
    provider.fence(cx, "thread");
    state.cmd_ok(cx, Command::ShutdownAllAndFlush);

    let fresh = SessionStore::open_at(test_store.root().clone()).unwrap();
    assert_eq!(
        fresh
            .load_index()
            .unwrap()
            .iter()
            .find(|m| m.id == "thread")
            .unwrap()
            .title,
        "persisted by writer"
    );
    let texts: Vec<_> = fresh
        .read_events("thread")
        .unwrap()
        .into_iter()
        .filter_map(|s| match s.event {
            AgentEvent::ItemCompleted(ThreadItem {
                content: ItemContent::AssistantMessage { text, .. },
                ..
            }) => Some(text),
            _ => None,
        })
        .collect();
    let bulk: Vec<_> = (0..600).map(|i| format!("bulk {i}")).collect();
    assert_eq!(texts[..2], ["first", "second"]);
    assert_eq!(texts[2..], bulk);
    assert_eq!(
        SettingsStore::new(test_store.root().clone())
            .profile_secrets(Settings::builtin_profile_id(ProviderKind::ClaudeCode))
            .unwrap()
            .get("ANTHROPIC_API_KEY")
            .map(String::as_str),
        Some("writer-secret")
    );
}

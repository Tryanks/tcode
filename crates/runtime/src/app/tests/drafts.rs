use super::*;

fn env_var(name: &str, value: &str, sensitive: bool) -> EnvVar {
    EnvVar {
        name: name.into(),
        value: value.into(),
        sensitive,
    }
}

fn model_spec(id: &str, name: &str, is_default: bool) -> agent::ModelSpec {
    agent::ModelSpec {
        id: id.into(),
        display_name: name.into(),
        is_default,
        options: Vec::new(),
    }
}

#[test]
fn send_turn_assembles_draft_context_and_attachment_paths() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-send-assembly-test");
    let root = test_store.root().clone();
    let attachment_path = root.join("sample.png");
    std::fs::write(&attachment_path, [1, 2, 3]).unwrap();
    stored_thread(
        &test_store,
        "assembled",
        ProviderKind::Codex,
        &root.join("project"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.open(cx, "assembled");
    state.cmd_ok(
        cx,
        Command::ToggleTerminalPanel {
            session_id: "assembled".into(),
        },
    );
    cx.run_until_seen(|v| !v.status("assembled").terminals.is_empty());
    let terminal = cx.seen().status("assembled").terminals[0].clone();
    state.cmd_ok(
        cx,
        Command::CaptureTerminalSelection {
            session_id: "assembled".into(),
            terminal_id: terminal.id,
            selection: Some(tcode_protocol::TerminalSelection {
                line_start: 12,
                line_end: 13,
                text: "cargo test\nok".into(),
            }),
        },
    );
    let side = tcode_core::session::ReviewSide::New;
    for comment in [
        ReviewComment::new(
            "src/lib.rs".into(),
            7,
            7,
            side,
            "Please fix".into(),
            "let bad = true;".into(),
            "section".into(),
            "Changes".into(),
            3,
            4,
        ),
        ReviewComment::new(
            "src/lib.rs".into(),
            7,
            8,
            side,
            "  Please avoid the unwrap.  ".into(),
            "@@ -7,1 +7,2 @@\n old\n+new".into(),
            "turn:3".into(),
            "Turn 4".into(),
            12,
            13,
        ),
    ] {
        state.cmd_ok(
            cx,
            Command::AddReviewComment {
                session_id: "assembled".into(),
                comment,
            },
        );
    }
    state.cmd_ok(
        cx,
        Command::SendTurn {
            session_id: "assembled".into(),
            text: "Explain this".into(),
            attachment_paths: vec![attachment_path.clone()],
        },
    );

    let SessionCommand::SendTurn {
        text, attachments, ..
    } = providers.started(cx, 0).next_command(cx)
    else {
        panic!("expected message");
    };
    assert_eq!(
        text,
        format!(
            "Explain this\n\n<terminal_context>\n- {} lines 12-13:\n  12 | cargo test\n  13 | ok\n</terminal_context>\n\n<review_comment sectionId=\"section\" sectionTitle=\"Changes\" filePath=\"src/lib.rs\" startIndex=\"3\" endIndex=\"4\" rangeLabel=\"+7\">\nPlease fix\n```diff\nlet bad = true;\n```\n</review_comment>\n\n<review_comment sectionId=\"turn:3\" sectionTitle=\"Turn 4\" filePath=\"src/lib.rs\" startIndex=\"12\" endIndex=\"13\" rangeLabel=\"+7 to +8\">\nPlease avoid the unwrap.\n```diff\n@@ -7,1 +7,2 @@\n old\n+new\n```\n</review_comment>",
            terminal.title
        )
    );
    assert_eq!(
        attachments,
        vec![Attachment {
            media_type: "image/png".into(),
            data_base64: "AQID".into(),
            source_path: Some(attachment_path.to_string_lossy().into_owned()),
        }]
    );
    let status = cx.seen().status("assembled");
    assert!(status.terminal_contexts.is_empty() && status.review_comment_drafts.is_empty());
}

#[test]
fn only_a_loaded_conversation_marks_a_thread_read() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-read-on-load-test");
    let store = (*test_store).clone();
    let mut meta = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/tmp/a"), None);
    meta.updated_at = 100;
    store.upsert_meta(&meta).unwrap();
    let id = meta.id.clone();
    let state = cx.new_entity(TestClientState::new(store));
    state.update(cx, |s, _| {
        s.settings.last_visited.insert(id.clone(), 50);
    });
    let unread =
        |state: &TestEntity| state.read(|s| s.index_snapshot().summary.activity[&id].unread);
    assert!(unread(&state));
    state.read(|s| {
        let a = &s.index_snapshot().summary.activity[&id];
        assert!(
            !a.working
                && !a.turn_running
                && a.background.is_idle()
                && a.unsettled == 0
                && !a.waiting_for_approval
                && !a.waiting_for_input
        );
    });

    state.deliver(cx, 1, subscribe_events(&id, None));
    state.deliver(cx, 2, unsubscribe_events(&id));
    cx.run_until_parked();
    assert!(unread(&state), "a late subscription is not a read");

    state.dispatch_command(
        cx,
        3,
        Command::MarkSessionRead {
            session_id: id.clone(),
            through: 100,
        },
    );
    assert!(!unread(&state));
    state.dispatch_command(
        cx,
        4,
        Command::MarkSessionRead {
            session_id: id.clone(),
            through: 80,
        },
    );
    assert!(!unread(&state));

    state.update(cx, |s, cx| {
        let mut parked = s.sessions.iter().find(|m| m.id == id).cloned().unwrap();
        parked.updated_at = 120;
        s.persist_meta(&parked, cx);
    });
    assert!(unread(&state));

    state.update(cx, |s, cx| s.settle_session(&id, cx));
    assert!(!unread(&state));
    state.update(cx, |s, cx| s.unsettle_session(&id, cx));
    assert!(unread(&state));
}

#[test]
fn draft_defaults_follow_history_within_current_account_and_model_settings() {
    let store = TestStore::new("tcode-draft-defaults");
    let project = Project::from_root(store.root().join("project"));
    let empty_project = Project::from_root(store.root().join("empty-project"));
    for p in [&project, &empty_project] {
        fs::create_dir_all(&p.root).unwrap();
        store.upsert_project(p).unwrap();
    }
    let opt = |id: &str, v| OptionSelection {
        id: id.into(),
        value: v,
    };
    for (id, provider, project_id, model, updated_at) in [
        (
            "older",
            ProviderKind::Codex,
            project.id.as_str(),
            "older-model",
            100,
        ),
        (
            "project",
            ProviderKind::ClaudeCode,
            project.id.as_str(),
            "team-model",
            500,
        ),
        (
            "global",
            ProviderKind::Acp,
            "other-project",
            "global-model",
            900,
        ),
        (
            "archived",
            ProviderKind::Codex,
            project.id.as_str(),
            "archived-model",
            1000,
        ),
    ] {
        stored_thread(&store, id, provider, &project.root, |m| {
            m.project_id = Some(project_id.into());
            m.model = Some(model.into());
            m.updated_at = updated_at;
            m.option_selections = vec![opt(agent::EFFORT_OPTION_ID, serde_json::json!("high"))];
            match id {
                "project" => {
                    m.profile_id = Some("team".into());
                    m.option_selections.extend([
                        opt("permissionMode", serde_json::json!("acceptEdits")),
                        opt("serviceTier", serde_json::json!("fast")),
                    ]);
                }
                "global" => m.acp_agent_id = Some("global-agent".into()),
                "archived" => m.archived_at = Some(1001),
                _ => {}
            }
        });
    }
    let mut settings = Settings {
        auto_settle_after_days: None,
        ..Settings::default()
    };
    settings.profiles.insert(
        "team".into(),
        ProviderProfile {
            kind: ProviderKind::ClaudeCode,
            settings: ProviderSettings {
                custom_models: vec!["team-model".into(), "team-next".into()],
                env: vec![env_var("ANTHROPIC_API_KEY", "", true)],
                ..Default::default()
            },
        },
    );
    settings.acp_agents.insert(
        "global-agent".into(),
        InstalledAgent {
            id: "global-agent".into(),
            name: "Global agent".into(),
            version: String::new(),
            icon: None,
            launch: agent::AcpLaunch::Custom {
                command: "global-agent".into(),
                args: Vec::new(),
                env: Vec::new(),
            },
            enabled: true,
            env: Vec::new(),
            launch_args: None,
        },
    );
    SettingsStore::new(store.root().clone())
        .save(&settings)
        .unwrap();
    store
        .save_models(
            ProviderKind::ClaudeCode,
            &[
                model_spec("native-default", "Default", true),
                model_spec("native-other", "Other", false),
            ],
        )
        .unwrap();

    let cx = &mut TestAppContext::default();
    let (state, _) = played_host(cx, &store);
    let start = |p: &Project, cwd: PathBuf| Command::StartDraft {
        project_id: p.id.clone(),
        cwd,
    };
    let draft = |r| match r {
        CommandResponse::SessionId(Some(id)) => id,
        other => panic!("{other:?}"),
    };
    let has_opt = |s: &SessionStatus, id: &str, val: Option<&str>| {
        s.provider_option_requested_selections
            .iter()
            .any(|o| o.id == id && val.is_none_or(|v| o.value == v))
    };

    let project_draft = draft(state.cmd_ok(cx, start(&project, project.root.clone())));
    state.open(cx, &project_draft);
    let s = cx.seen().status(&project_draft);
    assert_eq!(s.provider, ProviderKind::ClaudeCode);
    assert_eq!(s.requested_profile_id.as_deref(), Some("team"));
    assert_eq!(s.requested_model.as_deref(), Some("team-model"));
    assert!(has_opt(s, agent::EFFORT_OPTION_ID, Some("high")));
    assert!(has_opt(s, "permissionMode", Some("acceptEdits")));
    assert!(!has_opt(s, "serviceTier", None));

    let global_draft = draft(state.cmd_ok(cx, start(&empty_project, empty_project.root.clone())));
    state.open(cx, &global_draft);
    let s = cx.seen().status(&global_draft);
    assert_eq!(s.provider, ProviderKind::Acp);
    assert_eq!(s.requested_model.as_deref(), Some("global-model"));
    assert_eq!(s.acp_agent_id.as_deref(), Some("global-agent"));
    assert!(!has_opt(s, agent::EFFORT_OPTION_ID, None));

    let patch = |p: &str, patch| Command::UpdateProfileSettings {
        profile_id: p.into(),
        patch,
    };
    state.cmd_ok(
        cx,
        patch(
            "team",
            ProfileSettingsPatch::SetHiddenModels(vec!["team-model".into()]),
        ),
    );
    let reopened = draft(state.cmd_ok(cx, start(&project, project.root.clone())));
    assert_eq!(reopened, project_draft);
    state.open(cx, &reopened);
    let s = cx.seen().status(&reopened);
    assert_eq!(s.requested_profile_id.as_deref(), Some("team"));
    assert_eq!(s.requested_model.as_deref(), Some("team-next"));

    state.cmd_ok(
        cx,
        Command::UpdateAcpAgent {
            id: "global-agent".into(),
            patch: tcode_core::acp::AcpAgentPatch::SetEnabled { enabled: false },
        },
    );
    for p in ProviderKind::NATIVE {
        state.cmd_ok(
            cx,
            patch(
                Settings::builtin_profile_id(p),
                ProfileSettingsPatch::SetEnabled { enabled: false },
            ),
        );
    }
    state.cmd_ok(
        cx,
        patch(
            "team",
            ProfileSettingsPatch::SetHiddenModels(vec!["team-model".into(), "team-next".into()]),
        ),
    );
    for cwd in [project.root.clone(), project.root.join("fresh")] {
        assert_eq!(
            state.cmd_err_code(cx, start(&project, cwd)),
            "no_available_model"
        );
    }
    state.cmd_ok(
        cx,
        patch("claude", ProfileSettingsPatch::SetEnabled { enabled: true }),
    );
    state.cmd_ok(
        cx,
        patch(
            "claude",
            ProfileSettingsPatch::SetHiddenModels(vec!["native-default".into()]),
        ),
    );
    state.cmd_ok(
        cx,
        patch("team", ProfileSettingsPatch::SetEnabled { enabled: false }),
    );
    let fresh = draft(state.cmd_ok(cx, start(&project, project.root.join("fresh"))));
    state.open(cx, &fresh);
    let s = cx.seen().status(&fresh);
    assert_eq!(s.provider, ProviderKind::ClaudeCode);
    assert_eq!(s.requested_profile_id, None);
    assert_eq!(s.requested_model.as_deref(), Some("native-other"));
    state.cmd_ok(cx, Command::ShutdownAllAndFlush);
    let persisted = store.load_index().unwrap();
    for id in [&project_draft, &global_draft, &fresh] {
        assert!(!persisted.iter().any(|m| &m.id == id));
    }
}

#[test]
fn draft_model_selection_switches_to_the_rows_explicit_provider() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-draft-provider-selection-test");
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));

    state.update(cx, |s, cx| {
        let mut previous = SessionMeta::new(
            ProviderKind::Codex,
            PathBuf::from("/tmp/previous"),
            Some("gpt-5.6-sol".into()),
        );
        previous.project_id = Some("project-target".into());
        previous.option_selections.push(OptionSelection {
            id: "reasoningEffort".into(),
            value: serde_json::json!("high"),
        });
        s.sessions = vec![previous].into();
        s.start_draft("project-target".into(), PathBuf::from("/tmp/target"), cx);

        let draft = s.selected_session().unwrap();
        assert_eq!(draft.meta.provider, ProviderKind::Codex);
        assert_eq!(draft.meta.model.as_deref(), Some("gpt-5.6-sol"));

        s.host.set_active_model(
            s.selected.as_deref().unwrap_or_default(),
            ProviderKind::ClaudeCode,
            Some("claude-fable-5-1".into()),
            None,
            cx,
        );

        let draft = s.selected_session().unwrap();
        assert_eq!(draft.meta.provider, ProviderKind::ClaudeCode);
        assert_eq!(draft.meta.model.as_deref(), Some("claude-fable-5-1"));
        assert!(draft.meta.acp_agent_id.is_none());
        assert_eq!(
            draft.meta.option_selections,
            vec![OptionSelection {
                id: "permissionMode".into(),
                value: serde_json::json!("auto")
            }]
        );
        assert!(s.store.load_index().unwrap().is_empty());
    });
}

#[test]
fn model_switch_restores_last_effort_used_with_that_model() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-model-switch-effort-memory-test");
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));

    state.update(cx, |s, cx| {
        let mut sol = SessionMeta::new(
            ProviderKind::Codex,
            PathBuf::from("/tmp/sol"),
            Some("gpt-5.6-sol".into()),
        );
        sol.project_id = Some("project-target".into());
        sol.updated_at = 10;
        sol.option_selections.push(OptionSelection {
            id: "reasoningEffort".into(),
            value: serde_json::json!("max"),
        });
        let mut fable = SessionMeta::new(
            ProviderKind::ClaudeCode,
            PathBuf::from("/tmp/fable"),
            Some("claude-fable-5-1".into()),
        );
        fable.project_id = Some("project-target".into());
        fable.updated_at = 20;
        let mut other = sol.clone();
        other.profile_id = Some("second-account".into());
        other.updated_at = 15;
        other.option_selections = vec![OptionSelection {
            id: "reasoningEffort".into(),
            value: serde_json::json!("low"),
        }];
        s.sessions = vec![sol, other, fable].into();
        s.start_draft("project-target".into(), PathBuf::from("/tmp/target"), cx);
        let effort = |s: &TestClientState| {
            s.selected_session()
                .unwrap()
                .meta
                .option_selections
                .iter()
                .find(|o| o.id == "reasoningEffort")
                .map(|o| o.value.clone())
        };

        s.host.set_active_model(
            s.selected.as_deref().unwrap_or_default(),
            ProviderKind::Codex,
            Some("gpt-5.6-sol".into()),
            None,
            cx,
        );
        assert_eq!(
            s.selected_session().unwrap().meta.model.as_deref(),
            Some("gpt-5.6-sol")
        );
        assert_eq!(effort(s), Some(serde_json::json!("max")));

        s.host.set_active_model(
            s.selected.as_deref().unwrap_or_default(),
            ProviderKind::Codex,
            Some("gpt-5.6-sol".into()),
            Some("second-account".into()),
            cx,
        );
        assert_eq!(effort(s), Some(serde_json::json!("low")));
    });
}

#[test]
fn reopened_command_cache_seeds_a_draft_before_provider_start() {
    let test_store = TestStore::new("tcode-command-seed-test");
    let root = test_store.root().clone();
    let commands = vec![ProviderCommand {
        name: "review".into(),
        description: Some("Review changes".into()),
        kind: agent::ProviderCommandKind::Command,
    }];
    test_store
        .save_commands(
            &CommandsCacheKey::Native {
                provider: ProviderKind::ClaudeCode,
                home: None,
            },
            &commands,
        )
        .unwrap();

    let cx = &mut TestAppContext::default();
    let state = cx.new_entity(TestClientState::new(SessionStore::open_at(root).unwrap()));
    state.update(cx, |s, cx| {
        s.start_draft("project".into(), PathBuf::from("/tmp/project"), cx);
        let draft = s.selected_session().unwrap();
        assert_eq!(draft.meta.provider, ProviderKind::ClaudeCode);
        assert_eq!(draft.provider_commands, commands);
    });
}

#[test]
fn provider_binary_and_launch_arguments_follow_the_selected_profile() {
    let mut settings = Settings::default();
    let claude = settings.provider_mut(ProviderKind::ClaudeCode);
    claude.binary_path = Some(PathBuf::from("/custom/claude"));
    claude.launch_args = Some("--chrome --verbose".into());
    settings.provider_mut(ProviderKind::Codex).binary_path = Some(PathBuf::from("/custom/codex"));
    settings.provider_mut(ProviderKind::Pi).launch_args = Some("--verbose".into());

    let opts = |kind, st: &Settings| {
        session_options(
            &SessionMeta::new(kind, PathBuf::from("/x"), None),
            st,
            LaunchEnv::default(),
            McpServers::default(),
        )
        .unwrap()
    };
    let c = opts(ProviderKind::ClaudeCode, &settings);
    assert_eq!(c.binary_path, Some(PathBuf::from("/custom/claude")));
    assert_eq!(c.extra_args, vec!["--chrome", "--verbose"]);
    let x = opts(ProviderKind::Codex, &settings);
    assert_eq!(x.binary_path, Some(PathBuf::from("/custom/codex")));
    assert!(x.extra_args.is_empty());
    assert_eq!(
        opts(ProviderKind::Pi, &settings).extra_args,
        vec!["--verbose"]
    );
    settings
        .provider_mut(ProviderKind::Pi)
        .pi
        .trust_project_extensions = true;
    assert_eq!(
        opts(ProviderKind::Pi, &settings).extra_args,
        vec!["--verbose", "--approve"]
    );
}

#[test]
fn third_party_profile_launches_in_parallel_with_builtin() {
    let test_store = TestStore::new("tcode-profile-env");
    let mut state = TestClientState::new((*test_store).clone());
    let mut settings = state.settings.clone();
    settings.provider_mut(ProviderKind::ClaudeCode).env = vec![
        env_var("PLAIN", "visible", false),
        env_var("ANTHROPIC_API_KEY", "", true),
        env_var("UNSET_SECRET", "", true),
    ];
    settings.provider_mut(ProviderKind::ClaudeCode).shared_env = vec![
        env_var("SHARED", "all", false),
        env_var("SHARED_KEY", "", true),
        env_var("ANTHROPIC_MODEL", "shared-model", false),
    ];
    settings.profiles.insert(
        "klaude-kode".into(),
        ProviderProfile {
            kind: ProviderKind::ClaudeCode,
            settings: ProviderSettings {
                display_name: Some("Klaude Kode".into()),
                env: vec![
                    env_var("ANTHROPIC_BASE_URL", "https://api.kimi.com/coding/", false),
                    env_var("ANTHROPIC_MODEL", "k3[1m]", false),
                    env_var("ANTHROPIC_API_KEY", "", true),
                ],
                binary_path: Some(PathBuf::from("/opt/kimi/claude")),
                ..ProviderSettings::default()
            },
        },
    );
    state.settings = settings;
    let builtin_id = Settings::builtin_profile_id(ProviderKind::ClaudeCode);
    let harness = Settings::harness_secret_id(ProviderKind::ClaudeCode);
    state
        .settings_store
        .set_profile_secret(builtin_id, "ANTHROPIC_API_KEY", Some("sk-official"))
        .unwrap();
    state
        .settings_store
        .set_profile_secret("klaude-kode", "ANTHROPIC_API_KEY", Some("sk-kimi"))
        .unwrap();
    state
        .settings_store
        .set_profile_secret(&harness, "SHARED_KEY", Some("sk-shared"))
        .unwrap();
    let shared = [
        ("SHARED".to_string(), "all".to_string()),
        ("SHARED_KEY".to_string(), "sk-shared".to_string()),
        ("ANTHROPIC_MODEL".to_string(), "shared-model".to_string()),
    ];

    let env = launch_env_for_profile(
        &state.settings,
        "klaude-kode",
        state.settings_store.profile_secrets(&harness).unwrap(),
        state.settings_store.profile_secrets("klaude-kode").unwrap(),
    )
    .env;
    assert_eq!(env[..3], shared[..]);
    assert!(env.contains(&(
        "ANTHROPIC_BASE_URL".to_string(),
        "https://api.kimi.com/coding/".to_string()
    )));
    assert_eq!(
        LaunchEnv {
            env: env.clone(),
            home: None
        }
        .child_path(ProviderKind::ClaudeCode, "ANTHROPIC_MODEL"),
        Some(PathBuf::from("k3[1m]"))
    );
    assert!(env.contains(&("ANTHROPIC_API_KEY".to_string(), "sk-kimi".to_string())));

    let builtin = launch_env_for_profile(
        &state.settings,
        builtin_id,
        state.settings_store.profile_secrets(&harness).unwrap(),
        state.settings_store.profile_secrets(builtin_id).unwrap(),
    )
    .env;
    assert_eq!(
        builtin,
        shared
            .iter()
            .cloned()
            .chain([
                ("PLAIN".into(), "visible".into()),
                ("ANTHROPIC_API_KEY".into(), "sk-official".into())
            ])
            .collect::<Vec<_>>()
    );
    let cx = TestAppContext::default().host_cx();
    let builtin_meta = SessionMeta::new(ProviderKind::ClaudeCode, PathBuf::from("/x"), None);
    assert_eq!(
        smol::block_on(state.prepare_session_env(&builtin_meta, &cx))
            .unwrap()
            .env,
        builtin
    );
    assert!(!builtin.iter().any(|(k, _)| k == "ANTHROPIC_BASE_URL"));

    let mut meta = SessionMeta::new(
        ProviderKind::ClaudeCode,
        PathBuf::from("/x"),
        Some("k3[1m]".into()),
    );
    meta.profile_id = Some("klaude-kode".into());
    assert_eq!(
        state.resolve_profile_binary("klaude-kode"),
        Some(PathBuf::from("/opt/kimi/claude"))
    );
    let launch_env = smol::block_on(state.prepare_session_env(&meta, &cx)).unwrap();
    assert_eq!(launch_env.env, env);
    assert!(!launch_env.env.iter().any(|(k, _)| k == "UNSET_SECRET"));
    assert!(
        launch_env
            .env
            .iter()
            .any(|(k, v)| k == "ANTHROPIC_BASE_URL" && v == "https://api.kimi.com/coding/")
    );
    let opts = session_options(&meta, &state.settings, launch_env, McpServers::default()).unwrap();
    assert_eq!(opts.binary_path, Some(PathBuf::from("/opt/kimi/claude")));
}

#[test]
fn session_launch_scopes_mcp_registrations() {
    let reg = |name: &str, port| agent::McpRegistration {
        name: name.into(),
        url: format!("http://127.0.0.1:{port}/mcp"),
        bearer_token: format!("{name}-token"),
    };
    let preview = reg(agent::McpRegistration::SERVER_NAME_PREVIEW, 7);
    let computer = reg(agent::McpRegistration::SERVER_NAME_COMPUTER_USE, 10);
    let control = reg(agent::McpRegistration::SERVER_NAME_CONTROL, 11);
    let visualize = reg(agent::McpRegistration::SERVER_NAME_VISUALIZE, 12);
    for (provider, computer_supported) in [
        (ProviderKind::ClaudeCode, true),
        (ProviderKind::Codex, false),
    ] {
        let mut settings = Settings::default();
        for computer_enabled in [false, true] {
            settings.computer_use.enabled = computer_enabled;
            let meta = SessionMeta::new(provider, PathBuf::from("/x"), None);
            let servers = McpServers {
                preview: Some(preview.clone()),
                computer_use: Some(computer.clone()),
                control: Some(control.clone()),
                visualize: Some(visualize.clone()),
            };
            let options = session_options(&meta, &settings, LaunchEnv::default(), servers).unwrap();
            let expected: Vec<_> = [
                (true, &preview),
                (computer_enabled && computer_supported, &computer),
                (true, &control),
                (true, &visualize),
            ]
            .into_iter()
            .filter_map(|(on, r)| on.then_some((&r.name, &r.url, &r.bearer_token)))
            .collect();
            assert_eq!(
                options
                    .mcp_servers
                    .iter()
                    .map(|r| (&r.name, &r.url, &r.bearer_token))
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }
}

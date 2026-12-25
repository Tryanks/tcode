use super::*;

fn acp_agent(id: &str, name: &str, version: &str, launch: agent::AcpLaunch) -> InstalledAgent {
    InstalledAgent {
        id: id.into(),
        name: name.into(),
        version: version.into(),
        icon: None,
        launch,
        enabled: true,
        env: Vec::new(),
        hidden_models: Vec::new(),
        launch_args: None,
    }
}

fn fav_row(provider: ProviderKind, profile_id: Option<&str>, acp: Option<&str>) -> FavoriteModel {
    FavoriteModel::Row {
        provider,
        profile_id: profile_id.map(str::to_owned),
        acp_agent_id: acp.map(str::to_owned),
        model: "model".into(),
    }
}

#[test]
fn settings_patches_preserve_top_level_and_nested_siblings_over_the_pipe() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-settings-patch-isolation");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.update(cx, |s, cx| {
        s.update_settings(
            Settings {
                sidebar_collapsed: true,
                ..Settings::default()
            },
            cx,
        )
    });
    cx.run_until_parked();
    cx.drain_outgoing();
    for (id, patch) in [
        (41, SettingsPatch::ThemeMode(ThemeMode::Dark)),
        (
            42,
            SettingsPatch::BrowserHomeUrl(Some("https://example.com".into())),
        ),
        (43, SettingsPatch::BrowserAllowEvaluate(false)),
    ] {
        state.dispatch_command(cx, id, Command::PatchSettings { patch });
    }
    cx.run_until_parked();
    let outgoing = cx.drain_outgoing();
    let accepted: Vec<_> = outgoing
        .iter()
        .filter_map(|m| match m {
            HostMessage::Ack {
                id,
                result: Ok(CommandResponse::Unit),
            } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(accepted, [41, 42, 43]);
    assert!(outgoing.iter().any(|m| matches!(m, HostMessage::Event(EventEnvelope { request_id: None, topic: Topic::Settings, event: ServerEvent::SettingsReplaced(s), .. }) if s.sidebar_collapsed && s.theme_mode == ThemeMode::Dark && s.browser.home_url.as_deref() == Some("https://example.com") && !s.browser.allow_evaluate)));
}

#[test]
fn reset_settings_clears_preferences_but_keeps_credentials_installs_and_unknown_keys() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-reset-settings-scope-test");
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));
    let mut settings = Settings {
        theme_mode: ThemeMode::Dark,
        language: Some("zh-CN".into()),
        word_wrap_diffs: true,
        codex_binary: Some(PathBuf::from("/custom/codex")),
        claude_binary: Some(PathBuf::from("/custom/claude")),
        sidebar_collapsed: true,
        project_sort: tcode_core::settings::ProjectSort::NameAsc,
        sidebar_layout: tcode_core::settings::SidebarLayout::Grouped,
        ..Settings::default()
    };
    settings.browser.home_url = Some("https://example.com".into());
    settings.visualize.enabled = false;
    settings.tcode_plugins.insert("terminal".into(), false);
    settings.provider_mut(ProviderKind::Codex).env.push(EnvVar {
        name: "OPENAI_API_KEY".into(),
        value: "secret".into(),
        sensitive: true,
    });
    settings.profiles.insert(
        "work-claude".into(),
        ProviderProfile {
            kind: ProviderKind::ClaudeCode,
            settings: ProviderSettings::default(),
        },
    );
    settings.acp_agents.insert(
        "first".into(),
        acp_agent(
            "first",
            "First",
            "1.2.3",
            agent::AcpLaunch::Npx {
                package: "first-agent".into(),
                args: vec![],
                env: vec![],
            },
        ),
    );
    settings.collapsed_projects.push("project".into());
    let favorite = FavoriteModel::Row {
        provider: ProviderKind::Codex,
        profile_id: Some("work-codex".into()),
        acp_agent_id: None,
        model: "gpt-5.6-sol".into(),
    };
    settings.favorite_models.push(favorite.clone());
    settings.last_visited.insert("session".into(), 42);
    settings
        .unknown
        .insert("future_key".into(), serde_json::json!({"kept": true}));

    state.update(cx, |s, cx| {
        s.update_settings(settings, cx);
        s.reset_settings(cx);
        let r = &s.settings;
        assert_eq!(
            (
                r.theme_mode,
                &r.language,
                r.word_wrap_diffs,
                &r.browser.home_url
            ),
            (ThemeMode::System, &None, false, &None)
        );
        assert!(r.tcode_plugin_enabled("visualize") && r.tcode_plugin_enabled("terminal"));
        assert_eq!(r.provider(ProviderKind::Codex).env[0].value, "secret");
        assert!(
            r.profiles.contains_key("work-claude")
                && r.acp_agents.contains_key("first")
                && r.sidebar_collapsed
        );
        assert_eq!(
            (&r.codex_binary, &r.claude_binary),
            (
                &Some(PathBuf::from("/custom/codex")),
                &Some(PathBuf::from("/custom/claude"))
            )
        );
        assert_eq!(
            (
                &r.collapsed_projects,
                &r.favorite_models[..],
                r.project_sort,
                r.sidebar_layout
            ),
            (
                &vec!["project".to_string()],
                std::slice::from_ref(&favorite),
                tcode_core::settings::ProjectSort::NameAsc,
                tcode_core::settings::SidebarLayout::Grouped
            )
        );
        assert_eq!(
            (r.last_visited.get("session"), r.unknown.get("future_key")),
            (Some(&42), Some(&serde_json::json!({"kept": true})))
        );
    });
}

#[test]
fn unreadable_secrets_are_reported_and_never_written_over() {
    let test_store = TestStore::new("tcode-secrets-unreadable");
    std::fs::create_dir_all(test_store.root()).unwrap();
    let torn = r#"{"version":1,"profiles":{"codex":"#;
    std::fs::write(test_store.root().join("secrets.json"), torn).unwrap();
    let cx = &mut TestAppContext::default();
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));
    state.subscribe(cx, Topic::Providers);
    assert!(
        cx.seen()
            .providers()
            .secrets_unreadable
            .as_ref()
            .is_some_and(|e| e.contains("secrets.json"))
    );
    cx.drain_outgoing();
    state.dispatch_command(
        cx,
        43,
        Command::SetProfileSecret {
            profile_id: "codex".into(),
            name: "OPENAI_API_KEY".into(),
            value: Some("typed-again".into()),
        },
    );
    cx.run_until_parked();
    let outgoing = cx.drain_outgoing();
    assert!(outgoing.iter().any(|m| matches!(m, HostMessage::Event(EventEnvelope { event: ServerEvent::Runtime(RuntimeEvent::Error(RuntimeError::FileUnreadable { error })), .. }) if error.contains("secrets.json"))));
    assert!(!outgoing.iter().any(|m| matches!(m, HostMessage::Event(EventEnvelope { event: ServerEvent::ProvidersReplaced(s), .. }) if s.secret_names.get("codex").is_some_and(|n| !n.is_empty()))));
    state.update(cx, |s, _| s.close_store().unwrap());
    assert_eq!(
        std::fs::read_to_string(test_store.root().join("secrets.json")).unwrap(),
        torn
    );
}

fn usage_read_after_a_turn(
    cx: &mut TestAppContext,
    test_store: &TestStore,
) -> (
    TestEntity,
    Providers,
    Played,
    smol::channel::Sender<Result<serde_json::Value, String>>,
) {
    let account = test_store.root().join("account");
    write_files(
        &account,
        &[(
            ".claude.json",
            r#"{"oauthAccount":{"organizationType":"claude_max","planDisplayName":"Ultra"}}"#,
        )],
    );
    let mut settings = Settings::default();
    settings.provider_mut(ProviderKind::ClaudeCode).home_path = Some(account);
    test_store.save_settings(&settings);
    stored_thread(
        test_store,
        "thread",
        ProviderKind::ClaudeCode,
        &test_store.root().join("project"),
        |_| {},
    );
    let (state, providers) = played_host(cx, test_store);
    state.subscribe(cx, Topic::Providers);
    let provider = first_turn(&state, cx, &providers, "thread", 0);
    provider.play([turn_completed("turn", TurnStatus::Completed)]);
    let reply = loop {
        if let SessionCommand::ReadAccountUsage { reply } = cx.run_until_recv(&provider.commands) {
            break reply;
        }
    };
    cx.run_until_parked();
    (state, providers, provider, reply)
}

fn account_usage() -> serde_json::Value {
    serde_json::json!({"subscription_type":"max","rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":94,"resets_at":"2026-09-04T21:20:00+00:00"}}})
}

#[test]
fn a_turn_refreshes_only_its_profiles_usage_from_its_running_harness() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-turn-usage");
    let (_state, providers, _provider, reply) = usage_read_after_a_turn(cx, &test_store);
    assert_eq!(
        cx.seen().providers().usage_checking,
        HashSet::from(["claude".to_string()])
    );
    reply.try_send(Ok(account_usage())).unwrap();
    cx.run_until_seen(|v| v.providers().usage_checking.is_empty());
    let usage = &cx.seen().providers().provider_usage;
    assert_eq!(usage.keys().collect::<Vec<_>>(), ["claude"]);
    assert_eq!(
        (
            usage["claude"].plan.as_deref(),
            usage["claude"].windows.len(),
            providers.count()
        ),
        (Some("Ultra"), 1, 1)
    );
}

#[test]
fn hiding_models_keeps_an_accounts_usage_and_the_read_of_it_under_way() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-hidden-model-usage");
    let (state, _providers, _provider, reply) = usage_read_after_a_turn(cx, &test_store);
    let hide = |model: &str| Command::UpdateProfileSettings {
        profile_id: "claude".into(),
        patch: ProfileSettingsPatch::SetModelShown {
            model: model.into(),
            shown: false,
        },
    };
    state.cmd_ok(cx, hide("opus"));
    reply.try_send(Ok(account_usage())).unwrap();
    cx.run_until_seen(|v| v.providers().usage_checking.is_empty());
    state.cmd_ok(cx, hide("sonnet"));
    assert!(cx.seen().providers().provider_usage.contains_key("claude"));
}

fn inherited_profile(
    store: &TestStore,
    provider: ProviderKind,
    default_home: PathBuf,
    binary: &str,
    name: &str,
) -> (TestAppContext, TestEntity, PathBuf) {
    let mut host = TestClientState::new((**store).clone());
    let cfg = host.settings.provider_mut(provider);
    cfg.binary_path = Some(store.root().join(binary));
    cfg.home_path = Some(default_home);
    let mut cx = TestAppContext::default();
    let state = cx.new_entity(host);
    let id = extract!(
        state.cmd_ok(
            &mut cx,
            Command::CreateAccountProfile {
                provider,
                name: name.into(),
                inherit_config: true,
            },
        ),
        CommandResponse::ProfileId(id) => id
    );
    let home = store.root().join("profile-homes").join(&id);
    let profile = state.read(|s| s.settings.resolved_profile(&id).unwrap());
    assert_eq!(
        (
            profile.kind,
            profile.settings.display_name.as_deref(),
            profile.settings.home_path.as_ref()
        ),
        (provider, Some(name), Some(&home))
    );
    (cx, state, home)
}

#[cfg(unix)]
#[test]
fn another_claude_account_inherits_configuration_but_not_the_account() {
    let test_store = TestStore::new("tcode-account-profile-test");
    let (default, shared) = (
        test_store.root().join("claude-default"),
        test_store.root().join("shared"),
    );
    write_files(
        &default,
        &[
            (
                "settings.json",
                r#"{"model":"opus","apiKeyHelper":"/bin/key","permissions":{"allow":["Bash(ls)"]},"env":{"ANTHROPIC_API_KEY":"sk","ANTHROPIC_AUTH_TOKEN":"t","ANTHROPIC_BASE_URL":"https://proxy.test","FOO":"bar"}}"#,
            ),
            ("commands/ship.md", "Ship it."),
            ("skills/review/SKILL.md", "Review the diff."),
            ("plugins/known_marketplaces.json", r#"{"official":{}}"#),
            (".credentials.json", r#"{"claudeAiOauth":{}}"#),
            (
                ".claude.json",
                r#"{"oauthAccount":{"emailAddress":"work@example.com"}}"#,
            ),
            ("projects/-repo/x.jsonl", "{}"),
            ("history.jsonl", "{}"),
        ],
    );
    write_files(
        &shared,
        &[
            ("CLAUDE.md", "Answer briefly."),
            ("agents/reviewer.md", "Review."),
            ("skills/linked/SKILL.md", "Linked."),
        ],
    );
    std::os::unix::fs::symlink("../shared/CLAUDE.md", default.join("CLAUDE.md")).unwrap();
    std::os::unix::fs::symlink(shared.join("agents"), default.join("agents")).unwrap();
    std::os::unix::fs::symlink("../../shared/skills/linked", default.join("skills/linked"))
        .unwrap();
    std::os::unix::fs::symlink("..", default.join("skills/review/up")).unwrap();

    let (mut cx, state, home) = inherited_profile(
        &test_store,
        ProviderKind::ClaudeCode,
        default,
        "no-claude",
        "Claude Personal",
    );
    assert_eq!(
        state.cmd_err_code(
            &mut cx,
            Command::CreateAccountProfile {
                provider: ProviderKind::Pi,
                name: "Pi".into(),
                inherit_config: true
            }
        ),
        "no_account_login"
    );
    assert_eq!(
        std::fs::read_to_string(home.join(".claude.json")).unwrap(),
        r#"{"hasCompletedOnboarding":true}"#
    );
    let settings: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(
        settings,
        serde_json::json!({"model":"opus","permissions":{"allow":["Bash(ls)"]},"env":{"FOO":"bar"}})
    );
    for (copied, contents) in [
        ("CLAUDE.md", "Answer briefly."),
        ("agents/reviewer.md", "Review."),
        ("commands/ship.md", "Ship it."),
        ("skills/review/SKILL.md", "Review the diff."),
        ("skills/linked/SKILL.md", "Linked."),
    ] {
        assert_eq!(
            std::fs::read_to_string(home.join(copied)).unwrap(),
            contents,
            "{copied}"
        );
    }
    for copy in ["CLAUDE.md", "agents", "skills/linked"] {
        assert!(
            !std::fs::symlink_metadata(home.join(copy))
                .unwrap()
                .is_symlink(),
            "{copy}"
        );
    }
    for kept in [
        ".credentials.json",
        "projects",
        "history.jsonl",
        "plugins",
        "skills/review/up",
    ] {
        assert!(!home.join(kept).exists(), "{kept}");
    }
}

#[test]
fn another_codex_account_inherits_configuration_but_not_the_account() {
    let test_store = TestStore::new("tcode-codex-account-test");
    let default = test_store.root().join("codex-default");
    write_files(
        &default,
        &[
            ("config.toml", "model = \"gpt-6\"\n"),
            ("AGENTS.md", "Answer briefly."),
            ("auth.json", r#"{"tokens":{}}"#),
            ("sessions/rollout.jsonl", "{}"),
        ],
    );
    let (_, _, home) = inherited_profile(
        &test_store,
        ProviderKind::Codex,
        default,
        "no-codex",
        "Codex Work",
    );
    for (copied, contents) in [
        ("config.toml", "model = \"gpt-6\"\n"),
        ("AGENTS.md", "Answer briefly."),
    ] {
        assert_eq!(
            std::fs::read_to_string(home.join(copied)).unwrap(),
            contents
        );
    }
    for kept in ["auth.json", "sessions"] {
        assert!(!home.join(kept).exists(), "{kept}");
    }
}

#[test]
fn harness_launch_environment_keeps_its_own_proxy_and_ignores_the_tcode_proxy() {
    let mut settings = Settings::default();
    settings
        .apply(SettingsPatch::NetworkProxy(Some(
            "http://127.0.0.1:7890".into(),
        )))
        .unwrap();
    settings
        .provider_mut(ProviderKind::Codex)
        .shared_env
        .push(EnvVar {
            name: "HTTPS_PROXY".into(),
            value: "http://127.0.0.1:9999".into(),
            sensitive: false,
        });
    let codex = launch_env_for_profile(
        &settings,
        Settings::builtin_profile_id(ProviderKind::Codex),
        Default::default(),
        Default::default(),
    );
    assert_eq!(
        codex.env,
        vec![(
            "HTTPS_PROXY".to_string(),
            "http://127.0.0.1:9999".to_string()
        )]
    );
    let pi = launch_env_for_profile(
        &settings,
        Settings::builtin_profile_id(ProviderKind::Pi),
        Default::default(),
        Default::default(),
    );
    assert!(pi.env.is_empty());
}

#[test]
fn a_settings_edit_writes_the_field_it_names() {
    let test_store = TestStore::new("tcode-profile-patch-test");
    let mut host = TestClientState::new((*test_store).clone());
    let home = test_store.root().join("profile-homes").join("work");
    host.settings.profiles.insert(
        "work".into(),
        ProviderProfile {
            kind: ProviderKind::ClaudeCode,
            settings: ProviderSettings {
                home_path: Some(home.clone()),
                ..ProviderSettings::default()
            },
        },
    );
    let cx = &mut TestAppContext::default();
    let state = cx.new_entity(host);
    let var = |name: &str, value: &str| EnvVar {
        name: name.into(),
        value: value.into(),
        sensitive: false,
    };
    let model_shown = |model: &str, shown| ProfileSettingsPatch::SetModelShown {
        model: model.into(),
        shown,
    };
    for (profile, patch) in [
        (
            "work",
            ProfileSettingsPatch::SetHiddenModels(vec!["opus".into(), "haiku".into()]),
        ),
        ("work", model_shown("sonnet", false)),
        ("work", model_shown("sonnet", false)),
        ("work", model_shown("opus", true)),
        (
            "claude",
            ProfileSettingsPatch::SetBinaryPath(Some("/opt/claude".into())),
        ),
        (
            "work",
            ProfileSettingsPatch::SetHomePath(Some("/elsewhere".into())),
        ),
        (
            "claude",
            ProfileSettingsPatch::SetHomePath(Some("/home/.claude".into())),
        ),
        (
            "work",
            ProfileSettingsPatch::SetSharedEnv(vec![var("A", "1")]),
        ),
        (
            "claude",
            ProfileSettingsPatch::SetSharedEnv(vec![var(" A ", "1"), var("", "x")]),
        ),
        (
            "work",
            ProfileSettingsPatch::SetDisplayName(Some("  Office ".into())),
        ),
        (
            "pi",
            ProfileSettingsPatch::SetToggle {
                id: "trust_project_extensions".into(),
                enabled: true,
            },
        ),
        (
            "claude",
            ProfileSettingsPatch::SetHarnessEnabled { enabled: false },
        ),
    ] {
        state.cmd_ok(
            cx,
            Command::UpdateProfileSettings {
                profile_id: profile.into(),
                patch,
            },
        );
    }
    state.read(|s| {
        let claude = s.settings.provider(ProviderKind::ClaudeCode);
        let work = s.settings.resolved_profile("work").unwrap();
        assert_eq!(
            (
                &claude.binary_path,
                &work.settings.binary_path,
                &s.settings.profiles["work"].settings.binary_path
            ),
            (
                &Some(PathBuf::from("/opt/claude")),
                &Some(PathBuf::from("/opt/claude")),
                &None
            )
        );
        assert_eq!(
            (&work.settings.home_path, &claude.home_path),
            (&Some(home.clone()), &Some(PathBuf::from("/home/.claude")))
        );
        assert_eq!(
            (&claude.shared_env, &work.shared_env),
            (&vec![var("A", "1")], &vec![var("A", "1")])
        );
        assert_eq!(work.settings.hidden_models, ["haiku", "sonnet"]);
        assert!(claude.hidden_models.is_empty());
        assert!(
            work.settings.shared_env.is_empty()
                && work.settings.display_name.as_deref() == Some("Office")
        );
        assert!(
            s.settings
                .provider(ProviderKind::Pi)
                .pi
                .trust_project_extensions
                && !claude.enabled
                && !work.settings.enabled
                && s.settings.provider(ProviderKind::Codex).enabled
        );
    });
}

#[test]
fn installed_acp_duplicates_of_native_providers_only_serve_their_existing_sessions() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-native-acp-duplicates");
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));
    let draft = state.update(cx, |s, cx| {
        for id in ["cursor", "grok-build", "gemini"] {
            s.settings.acp_agents.insert(
                id.into(),
                acp_agent(
                    id,
                    id,
                    "",
                    agent::AcpLaunch::Custom {
                        command: id.into(),
                        args: vec![],
                        env: vec![],
                    },
                ),
            );
        }
        s.start_draft("project".into(), PathBuf::from("/tmp/project"), cx);
        s.selected.clone().unwrap()
    });
    for (req, id, selected) in [
        (1, "cursor", None),
        (2, "grok-build", None),
        (3, "gemini", Some("gemini")),
    ] {
        state.dispatch_command(
            cx,
            req,
            Command::SetActiveAcpAgent {
                session_id: draft.clone(),
                id: id.into(),
                model: None,
            },
        );
        state.read(|s| {
            assert_eq!(
                s.resident(&draft).unwrap().meta.acp_agent_id.as_deref(),
                selected,
                "{id}"
            )
        });
    }
    let mut existing = SessionMeta::new(ProviderKind::Acp, PathBuf::from("/tmp/project"), None);
    existing.acp_agent_id = Some("cursor".into());
    state.read(|s| {
        let opts = session_options(
            &existing,
            &s.settings,
            LaunchEnv::default(),
            McpServers::default(),
        )
        .unwrap();
        assert_eq!(opts.acp.map(|a| a.id).as_deref(), Some("cursor"));
    });
}

#[test]
fn marketplace_items_are_runtime_owned_views() {
    let test_store = TestStore::new("tcode-marketplace-view-test");
    let mut state = TestClientState::new((*test_store).clone());
    *state.acp_registry = Some(serde_json::from_str(r#"{"agents":[{"id":"first","name":"First","version":"1.2.3","description":"Supported agent","distribution":{"npx":{"package":"first-agent"}}},{"id":"claude-acp","name":"Hidden","distribution":{"npx":{"package":"hidden-agent"}}},{"id":"last","name":"Last","version":"4.5.6","description":"Unsupported agent","distribution":{}}]}"#).unwrap());
    state.settings.acp_agents.insert(
        "first".into(),
        acp_agent(
            "first",
            "First",
            "1.2.3",
            agent::AcpLaunch::Npx {
                package: "first-agent".into(),
                args: vec![],
                env: vec![],
            },
        ),
    );
    state.acp_installing.insert(
        "last".into(),
        acp::AcpInstall {
            operation: RuntimeOperationId(1),
            name: "Last".into(),
            cancelled: Default::default(),
        },
    );
    assert_eq!(
        state.acp_marketplace_items(),
        [
            AcpMarketplaceItem {
                id: "first".into(),
                name: "First".into(),
                version: "1.2.3".into(),
                description: "Supported agent".into(),
                installed: true,
                installing: false,
                supported: true
            },
            AcpMarketplaceItem {
                id: "last".into(),
                name: "Last".into(),
                version: "4.5.6".into(),
                description: "Unsupported agent".into(),
                installed: false,
                installing: true,
                supported: false
            },
        ]
    );
}

#[test]
fn an_unreadable_settings_file_is_never_written_over() {
    let store = TestStore::new("tcode-unreadable-settings");
    let path = store.root().join("settings.json");
    let newer = r#"{"profiles":{"work":{"kind":"claude_code","display_name":"Work"}},"theme_mode":"sepia"}"#;
    std::fs::write(&path, newer).unwrap();
    let cx = &mut TestAppContext::default();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    assert!(state.read(|s| s.settings.profiles.is_empty()));
    for (id, wrap) in [(1, true), (2, false)] {
        state.dispatch_command(
            cx,
            id,
            Command::PatchSettings {
                patch: SettingsPatch::WordWrapDiffs(wrap),
            },
        );
    }
    cx.run_until_parked();
    let refusals = cx
        .drain_outgoing()
        .into_iter()
        .filter(|m| {
            matches!(
                m,
                HostMessage::Event(EventEnvelope {
                    event: ServerEvent::Runtime(RuntimeEvent::Error(
                        RuntimeError::SettingsUnreadable { .. }
                    )),
                    ..
                })
            )
        })
        .count();
    assert_eq!(refusals, 2);
    state.update(cx, |s, _| s.close_store().unwrap());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
}

#[test]
fn a_new_profile_never_takes_over_a_directory_left_in_profile_homes() {
    let store = TestStore::new("tcode-profile-home-left");
    let left = store.root().join("profile-homes").join("work");
    let account = r#"{"oauthAccount":{"emailAddress":"work@example.com"}}"#;
    write_files(
        &left,
        &[
            (".claude.json", account),
            ("projects/-repo/session.jsonl", "{}"),
        ],
    );
    let cx = &mut TestAppContext::default();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.cmd_ok(
        cx,
        Command::CreateThirdPartyProfile {
            provider: ProviderKind::ClaudeCode,
            name: "Work".into(),
            base_url: "https://proxy.test".into(),
            model: None,
            api_key: "sk-test".into(),
            inherit_config: false,
        },
    );
    cx.run_until(|s| !s.settings.profiles.is_empty());
    let (id, home) = state.read(|s| {
        let (id, p) = s.settings.profiles.iter().next().unwrap();
        (id.clone(), p.settings.home_path.clone().unwrap())
    });
    assert_ne!(home, left);
    assert_eq!(home, store.root().join("profile-homes").join(&id));
    assert!(home.join(".claude.json").is_file());
    state.cmd_ok(cx, Command::DeleteProfile { profile_id: id });
    assert!(
        !home.exists()
            && std::fs::read_to_string(left.join(".claude.json")).unwrap() == account
            && left.join("projects/-repo/session.jsonl").is_file()
    );
}

#[test]
fn deleting_a_profile_takes_its_stars_with_it() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-delete-profile-stars");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.update(cx, |s, cx| {
        s.settings.profiles.insert(
            "second-account".into(),
            ProviderProfile {
                kind: ProviderKind::Codex,
                settings: Default::default(),
            },
        );
        for pid in [Some("second-account".to_owned()), None] {
            s.toggle_favorite_model(ProviderKind::Codex, pid, None, "model".into(), cx);
        }
        s.settings.acp_agents.insert(
            "custom:alpha".into(),
            acp_agent(
                "custom:alpha",
                "Alpha",
                "",
                agent::AcpLaunch::Custom {
                    command: "alpha".into(),
                    args: vec![],
                    env: vec![],
                },
            ),
        );
        s.toggle_favorite_model(
            ProviderKind::Acp,
            None,
            Some("custom:alpha".into()),
            "model".into(),
            cx,
        );
        s.settings
            .favorite_models
            .push(FavoriteModel::Id("older".into()));

        s.delete_profile("second-account", cx).detach();
        assert_eq!(
            s.settings.favorite_models,
            [
                fav_row(ProviderKind::Codex, None, None),
                fav_row(ProviderKind::Acp, None, Some("custom:alpha")),
                FavoriteModel::Id("older".into())
            ]
        );
        s.remove_acp_agent("custom:alpha", cx);
        assert_eq!(
            s.settings.favorite_models,
            [
                fav_row(ProviderKind::Codex, None, None),
                FavoriteModel::Id("older".into())
            ]
        );
    });
}

#[test]
fn a_token_the_server_cannot_be_asked_about_is_saved_only_when_saved_anyway() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-verify-host-token");
    let secrets = || -> serde_json::Value {
        std::fs::read(store.root().join("secrets.json"))
            .map(|b| serde_json::from_slice(&b).unwrap())
            .unwrap_or_default()
    };
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.update(cx, |s, _| {
        s.forge = tcode_services::forge::connect(SettingsStore::new(store.root().clone()), [])
    });
    let host = "127.0.0.1:1";
    state.patch(
        cx,
        SettingsPatch::SourceControlHost {
            host: host.into(),
            kind: tcode_core::pull_request::HostKind::Gitlab,
            enabled: Some(true),
            account: None,
        },
    );
    assert_eq!(
        state.cmd_ok(
            cx,
            Command::VerifyHostToken {
                host: host.into(),
                token: "unasked-token".into(),
                email: None
            }
        ),
        CommandResponse::TokenCheck(tcode_core::settings::TokenCheck::Unreachable { status: None })
    );
    assert!(secrets().get("@gitlab").is_none());
    state.cmd_ok(
        cx,
        Command::SetHostToken {
            host: host.into(),
            token: Some("unasked-token".into()),
            email: None,
        },
    );
    cx.run_until(|s| {
        s.settings_snapshot()
            .source_control
            .status
            .get(host)
            .is_some_and(|st| st.problem == Some(tcode_core::settings::HostProblem::Unverified))
    });
    assert_eq!(secrets()["@gitlab"][host], "unasked-token");
}

#[test]
fn github_secret_command_persists_separately_and_settings_never_replicate_it() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-github-secret-command");
    let settings_store = SettingsStore::new(store.root().clone());
    let persisted = || -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(store.root().join("secrets.json")).unwrap()).unwrap()
    };
    let mut legacy = Settings::default();
    legacy.profiles.insert(
        "github".into(),
        ProviderProfile {
            kind: ProviderKind::ClaudeCode,
            settings: ProviderSettings::default(),
        },
    );
    settings_store.save(&legacy).unwrap();
    std::fs::write(
        store.root().join("secrets.json"),
        r#"{"github":{"ANTHROPIC_API_KEY":"legacy-provider-secret"}}"#,
    )
    .unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.update(cx, |s, _| {
        s.forge = tcode_services::forge::connect(SettingsStore::new(store.root().clone()), [])
    });

    state.cmd_ok(
        cx,
        Command::SetHostToken {
            host: "GITHUB.COM".into(),
            token: Some("github-writer-secret".into()),
            email: None,
        },
    );
    assert_eq!(persisted()["@github"]["github.com"], "github-writer-secret");
    serde_json::from_value::<
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    >(persisted())
    .unwrap();
    assert_eq!(
        settings_store.profile_secrets("github").unwrap()["ANTHROPIC_API_KEY"],
        "legacy-provider-secret"
    );

    state.cmd_ok(
        cx,
        Command::SetProfileSecret {
            profile_id: "github".into(),
            name: "ANTHROPIC_API_KEY".into(),
            value: Some("provider-replacement-secret".into()),
        },
    );
    assert_eq!(
        settings_store.profile_secrets("github").unwrap()["ANTHROPIC_API_KEY"],
        "provider-replacement-secret"
    );
    assert_eq!(persisted()["@github"]["github.com"], "github-writer-secret");

    state.patch(
        cx,
        SettingsPatch::SourceControlHost {
            host: "github.com".into(),
            kind: tcode_core::pull_request::HostKind::Github,
            enabled: Some(false),
            account: Some(Some("sample".into())),
        },
    );
    state.patch(
        cx,
        SettingsPatch::SourceControlHost {
            host: "git.example.com".into(),
            kind: tcode_core::pull_request::HostKind::Github,
            enabled: Some(true),
            account: None,
        },
    );
    state.update(cx, |s, _| {
        let snap = s.settings_snapshot();
        assert!(
            !snap.source_control.hosts["github.com"].enabled
                && snap.source_control.hosts["github.com"].account.as_deref() == Some("sample")
                && snap.source_control.hosts["git.example.com"].enabled
        );
        assert!(
            !serde_json::to_string(&snap)
                .unwrap()
                .contains("github-writer-secret")
        );
    });

    state.cmd_ok(
        cx,
        Command::SetHostToken {
            host: "github.com".into(),
            token: None,
            email: None,
        },
    );
    assert!(persisted().get("@github").is_none());
    assert_eq!(
        settings_store.profile_secrets("github").unwrap()["ANTHROPIC_API_KEY"],
        "provider-replacement-secret"
    );
    state.cmd_ok(
        cx,
        Command::SetProfileSecret {
            profile_id: "github".into(),
            name: "ANTHROPIC_API_KEY".into(),
            value: None,
        },
    );
    assert!(settings_store.profile_secrets("github").unwrap().is_empty());
    assert!(
        !serde_json::to_string(&cx.drain_outgoing())
            .unwrap()
            .contains("github-writer-secret")
    );
    assert!(
        !std::fs::read_to_string(store.root().join("settings.json"))
            .unwrap()
            .contains("github-writer-secret")
    );

    let unreadable = r#"{"version":1,"profiles":{"claude":{"KEY":"unread-secret"}}}"#;
    std::fs::write(store.root().join("secrets.json"), unreadable).unwrap();
    assert_eq!(
        state.cmd_err_code(
            cx,
            Command::SetHostToken {
                host: "github.com".into(),
                token: Some("replacement".into()),
                email: None
            }
        ),
        "settings_write_failed"
    );
    assert_eq!(
        std::fs::read_to_string(store.root().join("secrets.json")).unwrap(),
        unreadable
    );
}

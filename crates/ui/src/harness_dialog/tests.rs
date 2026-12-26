use super::*;
use crate::test_client::ScriptedHost;
use crate::test_frames::{click, click_draw, draw, draw_settled, resize};
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use tcode_core::provider_status::ProviderAuth;
use tcode_core::settings::{ProviderProfile, ProviderSettings};
use tcode_protocol::{
    Command, ProviderVersionStatus, ProvidersStatus, Query, QueryResponse, ServerEvent, Topic,
};

fn host_with(
    settings: Settings,
    providers: ProvidersStatus,
    sessions: Vec<tcode_core::project::SessionMeta>,
    cx: &mut TestAppContext,
) -> ScriptedHost {
    seeded(ScriptedHost::local(cx), settings, providers, sessions, cx)
}

fn seeded(
    host: ScriptedHost,
    settings: Settings,
    providers: ProvidersStatus,
    sessions: Vec<tcode_core::project::SessionMeta>,
    cx: &mut TestAppContext,
) -> ScriptedHost {
    host.push(Topic::Settings, ServerEvent::SettingsSnapshot(settings));
    host.push(
        Topic::Providers,
        ServerEvent::ProvidersReplaced(Box::new(providers)),
    );
    host.seed_index(Vec::new(), sessions);
    cx.run_until_parked();
    cx.run_until_parked();
    host
}

fn sent_patches(host: &ScriptedHost) -> Vec<(String, ProfileSettingsPatch)> {
    host.commands()
        .into_iter()
        .filter_map(|(_, command)| match command {
            Command::UpdateProfileSettings { profile_id, patch } => Some((profile_id, patch)),
            _ => None,
        })
        .collect()
}

fn open<'a>(
    host: &ScriptedHost,
    harness: HarnessId,
    cx: &'a mut TestAppContext,
) -> (Entity<HarnessDialog>, &'a mut VisualTestContext) {
    let store = host.store.clone();
    let (dialog, cx) =
        cx.add_window_view(|window, cx| HarnessDialog::new(store, harness, true, window, cx));
    resize(cx, 900., 2400.);
    draw(cx);
    (dialog, cx)
}

fn retype(cx: &mut VisualTestContext, field: &'static str, text: &str) {
    let bounds = cx.debug_bounds(field).expect(field);
    cx.simulate_click(bounds.center(), Modifiers::default());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    cx.simulate_input(text);
}

fn ready(email: Option<&str>, label: Option<&str>) -> ProviderSnapshot {
    ProviderSnapshot {
        checked_at: Some(1),
        installed: true,
        version: Some("2.1.318".into()),
        status: Some(ProviderStatusKind::Ready),
        auth: Some(ProviderAuth {
            status: AuthStatus::Authenticated,
            label: label.map(Into::into),
            email: email.map(Into::into),
        }),
        ..ProviderSnapshot::default()
    }
}

fn settings_and_status() -> (Settings, ProvidersStatus) {
    let mut settings = Settings::default();
    settings.profiles.insert(
        "work".into(),
        ProviderProfile {
            kind: ProviderKind::ClaudeCode,
            settings: ProviderSettings {
                display_name: Some("Work".into()),
                ..ProviderSettings::default()
            },
        },
    );
    settings.acp_agents.insert(
        "gemini".into(),
        tcode_core::acp::InstalledAcpAgent {
            id: "gemini".into(),
            name: "Gemini CLI".into(),
            version: "0.31.0".into(),
            icon: None,
            launch: agent::AcpLaunch::Npx {
                package: "@google/gemini-cli".into(),
                args: vec!["--experimental-acp".into()],
                env: Vec::new(),
            },
            enabled: true,
            hidden_models: Vec::new(),
            env: Vec::new(),
            launch_args: None,
        },
    );
    let mut status = ProvidersStatus {
        harnesses: ProviderKind::NATIVE
            .into_iter()
            .map(HarnessDescription::native)
            .chain([HarnessDescription {
                acp_agent_id: Some("gemini".into()),
                launch_summary: Some("npx @google/gemini-cli --experimental-acp".into()),
                launch_args: true,
                mcp_servers: true,
                ..HarnessDescription::native(ProviderKind::Acp)
            }])
            .collect(),
        ..ProvidersStatus::default()
    };
    for id in [
        "claude",
        "work",
        "pi",
        "codex",
        "opencode",
        "native:cursor",
        "native:grok",
    ] {
        status.provider_snapshots.insert(
            id.into(),
            ready(
                (id == "claude").then_some("user@example.com"),
                (id == "claude").then_some("Claude Max Subscription"),
            ),
        );
    }
    (settings, status)
}

#[gpui::test]
fn sections_follow_the_harness_description(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (settings, status) = settings_and_status();
    let host = host_with(settings, status, Vec::new(), cx);
    assert_eq!(
        host.store
            .read_with(cx, |store, _| store.provider_profile_display_name("claude")),
        "Claude Code",
        "the harness account needs no telling apart from the one that carries a name"
    );
    assert_eq!(
        host.store
            .read_with(cx, |store, _| store.provider_profile_display_name("work")),
        "Claude Code (Work)",
        "the account the user named is the one that says which it is"
    );
    for (harness, present, absent) in [
        (
            HarnessId::Native(ProviderKind::ClaudeCode),
            &[
                "harness-accounts",
                "harness-account-work",
                "harness-add-account",
                "harness-add-endpoint",
                "harness-field-Binary",
                "harness-field-LaunchArgs",
                "harness-plugins",
                "harness-permission",
            ][..],
            &["harness-field-ConfigDir", "harness-remove-agent"][..],
        ),
        (
            HarnessId::Native(ProviderKind::Codex),
            &[
                "harness-accounts",
                "harness-add-account",
                "harness-plugins",
                "harness-permission",
            ][..],
            &["harness-add-endpoint", "harness-field-LaunchArgs"][..],
        ),
        (
            HarnessId::Native(ProviderKind::Pi),
            &[
                "harness-models",
                "harness-field-ConfigDir",
                "harness-toggle-trust_project_extensions",
                "harness-plugins",
            ][..],
            &["harness-accounts", "harness-permission"][..],
        ),
        (
            HarnessId::Acp("gemini".into()),
            &["harness-field-LaunchArgs", "harness-remove-agent"][..],
            &[
                "harness-accounts",
                "harness-models",
                "harness-field-Binary",
                "harness-plugins",
                "harness-permission",
            ][..],
        ),
    ] {
        let (_dialog, cx) = open(&host, harness.clone(), cx);
        for selector in present {
            assert!(
                cx.debug_bounds(selector).is_some(),
                "{harness:?} must show {selector}"
            );
        }
        for selector in absent {
            assert!(
                cx.debug_bounds(selector).is_none(),
                "{harness:?} must not show {selector}"
            );
        }
    }
}

fn env_var(name: &str, value: &str) -> EnvVar {
    EnvVar {
        name: name.into(),
        value: value.into(),
        sensitive: false,
    }
}

fn gateway(base_url: &str, model: &str) -> ProviderProfile {
    ProviderProfile {
        kind: ProviderKind::ClaudeCode,
        settings: ProviderSettings {
            env: vec![
                env_var("ANTHROPIC_BASE_URL", base_url),
                env_var("ANTHROPIC_MODEL", model),
            ],
            custom_models: vec![model.into()],
            ..Default::default()
        },
    }
}

fn model_shown(model: &str, shown: bool) -> ProfileSettingsPatch {
    ProfileSettingsPatch::SetModelShown {
        model: model.into(),
        shown,
    }
}

fn model(id: &str) -> agent::ModelSpec {
    agent::ModelSpec {
        id: id.into(),
        display_name: id.into(),
        is_default: true,
        options: Vec::new(),
        hears: false,
    }
}

#[gpui::test]
fn model_switches_edit_the_default_account_and_each_profile_separately(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (mut settings, mut status) = settings_and_status();
    let kind = ProviderKind::ClaudeCode;
    status.model_catalogs.insert(kind, vec![model("native")]);
    settings
        .profiles
        .get_mut("work")
        .unwrap()
        .settings
        .hidden_models = vec!["native".into()];
    settings
        .profiles
        .insert("gateway".into(), gateway("https://gateway.test", "private"));
    let host = host_with(settings, status, Vec::new(), cx);
    let (_, cx) = open(&host, HarnessId::Native(kind), cx);
    click(cx, "model-shown-0");
    click(cx, "harness-account-claude");
    assert!(cx.debug_bounds("harness-field-Name").is_some());
    assert!(cx.debug_bounds("harness-models").is_none());
    click(cx, "harness-back");
    click(cx, "harness-account-work");
    click(cx, "model-shown-0");
    click(cx, "harness-back");
    click(cx, "harness-account-gateway");
    click(cx, "model-shown-0");
    click_draw(cx, "harness-field-CustomModel");
    cx.simulate_input("extra");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        sent_patches(&host),
        vec![
            ("claude".into(), model_shown("native", false)),
            ("work".into(), model_shown("native", true)),
            ("gateway".into(), model_shown("private", false)),
            (
                "gateway".into(),
                ProfileSettingsPatch::SetCustomModels(vec!["private".into(), "extra".into()])
            ),
        ]
    );
}

#[gpui::test]
fn quick_model_switches_all_reach_the_host_in_the_form_its_protocol_takes(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let kind = ProviderKind::ClaudeCode;
    let edit = |patch| Command::UpdateProfileSettings {
        profile_id: "claude".into(),
        patch,
    };
    let hidden = |models: &[&str]| {
        edit(ProfileSettingsPatch::SetHiddenModels(
            models.iter().map(|model| (*model).to_owned()).collect(),
        ))
    };
    for (protocol, expected) in [
        (
            40,
            vec![
                hidden(&["one"]),
                Command::ReloadProvider,
                hidden(&["one", "two"]),
                Command::ReloadProvider,
                hidden(&["one", "two", "three"]),
                Command::ReloadProvider,
                hidden(&["two"]),
                Command::ReloadProvider,
            ],
        ),
        (
            41,
            vec![
                edit(model_shown("one", false)),
                edit(model_shown("two", false)),
                edit(model_shown("three", false)),
                edit(model_shown("two", false)),
            ],
        ),
    ] {
        let (settings, mut status) = settings_and_status();
        status
            .model_catalogs
            .insert(kind, vec![model("one"), model("two"), model("three")]);
        let host = ScriptedHost::remote_at(protocol, cx);
        let host = seeded(host, settings.clone(), status, Vec::new(), cx);
        let (_, cx) = open(&host, HarnessId::Native(kind), cx);
        host.drain_outgoing();
        let mut sent = Vec::new();
        let answer = |cx: &mut VisualTestContext, sent: &mut Vec<Command>| {
            for (id, command) in host.commands() {
                host.ack(id, Ok(tcode_protocol::CommandResponse::Unit));
                sent.push(command);
            }
            draw(cx);
        };
        click(cx, "model-shown-0");
        click(cx, "model-shown-1");
        answer(cx, &mut sent);
        click(cx, "model-shown-2");
        answer(cx, &mut sent);
        let shown_again_elsewhere = ServerEvent::SettingsReplaced(settings);
        host.push(Topic::Settings, shown_again_elsewhere);
        draw(cx);
        click(cx, "model-shown-1");
        answer(cx, &mut sent);
        assert_eq!(sent, expected, "protocol {protocol}");
    }
}

#[gpui::test]
fn an_unnamed_env_row_keeps_its_sensitivity_choice_across_a_host_refresh(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (settings, status) = settings_and_status();
    let host = host_with(settings.clone(), status, Vec::new(), cx);
    let (_, cx) = open(&host, HarnessId::Native(ProviderKind::ClaudeCode), cx);
    click(cx, "claude-env-add");
    click(cx, "claude-env-sensitive-1");
    host.push(Topic::Settings, ServerEvent::SettingsReplaced(settings));
    draw_settled(cx);
    sent_patches(&host);
    retype(cx, "claude-env-name-1", "LOG_LEVEL");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        sent_patches(&host),
        [(
            "claude".into(),
            ProfileSettingsPatch::SetSharedEnv(vec![env_var("LOG_LEVEL", "")])
        )]
    );
}

#[gpui::test]
fn account_edits_the_host_has_not_confirmed_stay_in_the_ones_after_them(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (mut settings, status) = settings_and_status();
    settings
        .profiles
        .insert("gateway".into(), gateway("https://old.test", "private"));
    let host = host_with(settings, status, Vec::new(), cx);
    let (_, cx) = open(&host, HarnessId::Native(ProviderKind::ClaudeCode), cx);
    click(cx, "harness-account-gateway");
    sent_patches(&host);
    for (field, text) in [
        ("harness-field-BaseUrl", "https://new.test"),
        ("harness-field-Model", "fast"),
        ("harness-field-CustomModel", "extra"),
        ("harness-field-CustomModel", "more"),
    ] {
        retype(cx, field, text);
        cx.simulate_keystrokes("enter");
        draw(cx);
    }
    let custom = |models: &[&str]| {
        ProfileSettingsPatch::SetCustomModels(
            models.iter().map(|model| (*model).to_owned()).collect(),
        )
    };
    assert_eq!(
        sent_patches(&host)
            .into_iter()
            .map(|(_, patch)| patch)
            .collect::<Vec<_>>(),
        [
            ProfileSettingsPatch::SetEnv(gateway("https://new.test", "private").settings.env),
            ProfileSettingsPatch::SetEnv(gateway("https://new.test", "fast").settings.env),
            custom(&["fast"]),
            custom(&["fast", "extra"]),
            custom(&["fast", "extra", "more"]),
        ]
    );
}

#[gpui::test]
fn an_older_host_keeps_acp_favorites_without_a_visibility_switch(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (settings, mut status) = settings_and_status();
    status
        .acp_models
        .insert("gemini".into(), vec![model("pro")]);
    let host = ScriptedHost::remote_at(40, cx);
    let host = seeded(host, settings, status, Vec::new(), cx);
    let (_, cx) = open(&host, HarnessId::Acp("gemini".into()), cx);
    assert!(cx.debug_bounds("model-shown-0").is_none());
    host.drain_outgoing();
    click(cx, "model-fav-0");
    assert!(matches!(
        host.commands().as_slice(),
        [(_, Command::ToggleFavoriteModel {
            acp_agent_id: Some(agent), model, ..
        })] if agent == "gemini" && model == "pro"
    ));
}

#[gpui::test]
fn an_acp_model_switch_and_favorite_target_the_installed_agent(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (mut settings, mut status) = settings_and_status();
    settings.acp_agents.get_mut("gemini").unwrap().hidden_models =
        vec!["other".into(), "pro".into()];
    status
        .acp_models
        .insert("gemini".into(), vec![model("pro")]);
    let host = ScriptedHost::remote_at(41, cx);
    let host = seeded(host, settings, status, Vec::new(), cx);
    let (_, cx) = open(&host, HarnessId::Acp("gemini".into()), cx);
    assert!(cx.debug_bounds("harness-field-CustomModel").is_none());
    host.drain_outgoing();
    click(cx, "model-shown-0");
    click(cx, "model-fav-0");
    let commands = host.commands();
    assert!(
        matches!(
            commands.as_slice(),
            [
                (_, Command::UpdateAcpAgent {
                    id,
                    patch: tcode_core::acp::AcpAgentPatch::SetModelShown { model: switched, shown: true },
                }),
                (_, Command::ToggleFavoriteModel {
                    provider: ProviderKind::Acp,
                    profile_id: None,
                    acp_agent_id: Some(agent),
                    model,
                }),
            ] if id == "gemini" && switched == "pro" && agent == "gemini" && model == "pro"
        ),
        "{commands:?}"
    );
}

#[gpui::test]
fn unreadable_secrets_are_said_beside_the_variables(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (settings, mut status) = settings_and_status();
    status.secrets_unreadable = Some("secrets.json is unreadable".into());
    let host = host_with(settings, status, Vec::new(), cx);
    let (_dialog, cx) = open(&host, HarnessId::Native(ProviderKind::Pi), cx);
    assert!(cx.debug_bounds("harness-secrets-unreadable").is_some());
}

#[gpui::test]
fn a_harness_shows_its_own_mcp_servers_and_saves_its_default_permission(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (settings, status) = settings_and_status();
    let host = host_with(settings, status, Vec::new(), cx);
    host.drain_outgoing();
    let (_dialog, cx) = open(&host, HarnessId::Native(ProviderKind::ClaudeCode), cx);
    assert!(cx.debug_bounds("harness-native-mcp").is_none());
    let id = host
        .queries()
        .into_iter()
        .find_map(|(id, query)| match query {
            Query::NativeMcpServers { profile_id } => {
                assert_eq!(profile_id, "claude");
                Some(id)
            }
            _ => None,
        })
        .expect("opening asks the host");
    host.reply_query(
        id,
        Ok(QueryResponse::NativeMcpServers(vec![
            agent::NativeMcpServer {
                name: "linear".into(),
                remote: true,
                target: "https://mcp.linear.app".into(),
                enabled: true,
            },
        ])),
    );
    cx.run_until_parked();
    draw_settled(cx);
    assert!(cx.debug_bounds("harness-native-mcp-linear").is_some());

    click_draw(cx, "harness-permission");
    draw_settled(cx);
    click_draw(cx, "harness-permission-acceptEdits");
    cx.run_until_parked();
    let saved = host.commands().into_iter().any(|(_, cmd)| {
        matches!(
            cmd,
            Command::UpdateProfileSettings { profile_id, patch }
                if profile_id == "claude"
                    && patch == ProfileSettingsPatch::SetDefaultPermission(Some("acceptEdits".into()))
        )
    });
    assert!(saved, "the choice reaches the host");
}

#[gpui::test]
fn states_show_as_banners_and_a_missing_cli_as_its_install(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (mut settings, mut status) = settings_and_status();
    settings.provider_mut(ProviderKind::ClaudeCode).enabled = false;
    settings.profiles.get_mut("work").unwrap().settings.enabled = false;
    status.provider_snapshots.insert(
        "pi".into(),
        ProviderSnapshot {
            checked_at: Some(1),
            installed: true,
            status: Some(ProviderStatusKind::Error),
            diagnostic: Some(ProviderProbeDiagnostic::FailedCli),
            message: Some("exit status: 1: Error: Cannot find module 'node:sqlite'".into()),
            ..ProviderSnapshot::default()
        },
    );
    status.provider_snapshots.insert(
        "native:cursor".into(),
        ProviderSnapshot {
            checked_at: Some(1),
            installed: false,
            status: Some(ProviderStatusKind::Error),
            diagnostic: Some(ProviderProbeDiagnostic::MissingCli),
            ..ProviderSnapshot::default()
        },
    );
    status.provider_snapshots.insert(
        "opencode".into(),
        ProviderSnapshot {
            version: Some("1.19.5".into()),
            supported_from: Some("2.0.6".into()),
            ..ready(None, None)
        },
    );
    status.provider_versions.insert(
        ProviderKind::Codex,
        ProviderVersionStatus {
            installed: Some("0.166.0".into()),
            latest: Some("0.167.0".into()),
            update_available: true,
            update_command: Some("npm install -g @openai/codex".into()),
            ..ProviderVersionStatus::default()
        },
    );
    let host = host_with(settings, status, Vec::new(), cx);
    for (harness, present, absent) in [
        (
            ProviderKind::ClaudeCode,
            &["harness-banner-disabled", "harness-run"][..],
            &["harness-banner-failed", "harness-install"][..],
        ),
        (
            ProviderKind::Pi,
            &["harness-banner-failed"][..],
            &["harness-banner-disabled"][..],
        ),
        (
            ProviderKind::Codex,
            &["harness-banner-update"][..],
            &["harness-banner-disabled", "harness-banner-outdated"][..],
        ),
        (
            ProviderKind::OpenCode,
            &["harness-banner-outdated"][..],
            &["harness-banner-failed", "harness-install"][..],
        ),
        (
            ProviderKind::Cursor,
            &["harness-install"][..],
            &["harness-run", "harness-models", "harness-accounts"][..],
        ),
    ] {
        let (_dialog, cx) = open(&host, HarnessId::Native(harness), cx);
        for selector in present {
            assert!(
                cx.debug_bounds(selector).is_some(),
                "{harness:?}: {selector}"
            );
        }
        for selector in absent {
            assert!(
                cx.debug_bounds(selector).is_none(),
                "{harness:?}: no {selector}"
            );
        }
    }
}

#[gpui::test]
fn fields_are_saved_as_they_are_left(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (settings, status) = settings_and_status();
    let host = host_with(settings, status, Vec::new(), cx);
    let (_, cx) = open(&host, HarnessId::Native(ProviderKind::ClaudeCode), cx);
    sent_patches(&host);

    let field = cx.debug_bounds("harness-field-Binary").unwrap();
    cx.simulate_click(field.center(), Modifiers::default());
    cx.simulate_input("/opt/claude");
    cx.simulate_keystrokes("enter");
    draw(cx);

    click_draw(cx, "harness-account-work");
    retype(cx, "harness-field-Name", "Office");
    click_draw(cx, "harness-back");

    assert_eq!(
        sent_patches(&host),
        vec![
            (
                "claude".into(),
                ProfileSettingsPatch::SetBinaryPath(Some("/opt/claude".into()))
            ),
            (
                "work".into(),
                ProfileSettingsPatch::SetDisplayName(Some("Office".into()))
            ),
        ]
    );
}

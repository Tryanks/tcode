use super::*;
use crate::test_client::ScriptedHost;
use crate::test_frames::{click_draw, draw, draw_settled, resize};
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
    let host = ScriptedHost::local(cx);
    host.push(Topic::Settings, ServerEvent::SettingsSnapshot(settings));
    host.push(Topic::Providers, ServerEvent::ProvidersReplaced(providers));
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
        "Claude Code (user)",
        "beside a second account, the default one is named for who it is"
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
            &[
                "harness-models",
                "harness-field-ConfigDir",
                "harness-remove-agent",
            ][..],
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
    let name = cx.debug_bounds("harness-field-Name").unwrap();
    cx.simulate_click(name.center(), Modifiers::default());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    cx.simulate_input("Office");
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

#[gpui::test]
fn deleting_an_account_counts_the_threads_that_move(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let (settings, status) = settings_and_status();
    let thread = |id: &str, profile: Option<&str>| {
        let mut meta = tcode_core::test_support::meta(id, ProviderKind::ClaudeCode, None);
        meta.profile_id = profile.map(Into::into);
        meta
    };
    let host = host_with(
        settings,
        status,
        vec![
            thread("1", Some("work")),
            thread("2", Some("work")),
            thread("3", None),
        ],
        cx,
    );
    let (title, body) = host.store.read_with(cx, |store, _| {
        delete_confirmation(store, "work", ProviderKind::ClaudeCode, false)
    });
    assert_eq!(title, "Delete Claude Code (Work)?");
    assert_eq!(
        body,
        "Also deletes the config directory Tcode created for it, with its sessions and \
             sign-in. The 2 threads still using it switch to Claude Code (user)."
    );
}

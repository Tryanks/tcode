use agent::{PluginInstallation, PluginSource};
use gpui::{TestAppContext, VisualTestContext};
use tcode_core::settings::{ProviderProfile, ProviderSettings, Settings, SettingsPatch};
use tcode_protocol::{
    Command, CommandResponse, PluginMarketplaceCount, PluginOfferAccount, ProvidersStatus, Query,
    QueryResponse, ServerEvent, Topic,
};

use super::*;
use crate::settings_page::SettingsPage;
use crate::test_client::{ScriptedHost, project_at};
use crate::test_frames::{click_draw, draw_settled, draw_ticks, resize};

const ROOT: &str = "/host/work/tcode";

fn replicate(
    host: &ScriptedHost,
    catalogs: Vec<ProviderPluginCatalog>,
    cx: &mut VisualTestContext,
) {
    host.push(Topic::Providers, providers(catalogs));
    cx.run_until_parked();
    draw(cx);
}

fn take_commands(host: &ScriptedHost, cx: &mut VisualTestContext) -> Vec<Command> {
    let mut commands = Vec::new();
    loop {
        cx.run_until_parked();
        let batch = host.commands();
        if batch.is_empty() {
            return commands;
        }
        for (id, command) in batch {
            commands.push(command);
            host.ack(id, Ok(CommandResponse::Unit));
        }
    }
}

fn providers(plugins: Vec<ProviderPluginCatalog>) -> ServerEvent {
    ServerEvent::ProvidersReplaced(Box::new(ProvidersStatus {
        plugins,
        harnesses: ProviderKind::NATIVE
            .into_iter()
            .map(tcode_protocol::HarnessDescription::native)
            .collect(),
        ..Default::default()
    }))
}

fn settings() -> Settings {
    let mut settings = Settings {
        last_project_id: Some("tcode".into()),
        ..Default::default()
    };
    settings.profiles.insert(
        "user".into(),
        ProviderProfile {
            kind: ProviderKind::ClaudeCode,
            settings: ProviderSettings {
                display_name: Some("user".into()),
                ..ProviderSettings::default()
            },
        },
    );
    settings
}

fn entry(id: &str, actions: Vec<PluginAction>) -> ProviderPluginEntry {
    let (name, marketplace) = id.split_once('@').unwrap();
    ProviderPluginEntry {
        id: id.into(),
        name: name.into(),
        version: Some("1.0.0".into()),
        latest_version: None,
        description: Some(format!("The {name} plugin")),
        source: PluginSource {
            marketplace: Some(marketplace.into()),
            kind: PluginSourceKind::LocalPath,
        },
        installations: Vec::new(),
        enabled: Tri::Unknown,
        declared: None,
        always_on: None,
        errors: Vec::new(),
        actions,
        diagnostics: Vec::new(),
    }
}

fn installed(mut entry: ProviderPluginEntry, scope: PluginScope, on: bool) -> ProviderPluginEntry {
    entry.installations.push(PluginInstallation {
        scope,
        location: Some(format!("/host/cache/{}", entry.name).into()),
        version: entry.version.clone(),
        scope_enabled: Some(on),
        other_project: false,
    });
    entry.enabled = Tri::from(on);
    entry
}

fn catalog(
    profile: &str,
    cwd: Option<&str>,
    entries: Vec<ProviderPluginEntry>,
) -> ProviderPluginCatalog {
    ProviderPluginCatalog {
        profile_id: profile.into(),
        context_cwd: cwd.map(PathBuf::from),
        marketplaces: vec![ProviderPluginMarketplace {
            name: "mkt".into(),
            source: "/host/mkt".into(),
            kind: PluginSourceKind::LocalPath,
            location: None,
        }],
        marketplace_actions: vec![MarketplaceAction::Add],
        entries,
        errors: Vec::new(),
        state: PluginCatalogState::Fresh,
        loading: false,
        pending: Vec::new(),
        challenges: Vec::new(),
    }
}

const USER: PluginScope = PluginScope::User;
const PROJECT: PluginScope = PluginScope::Project;

fn catalogs() -> Vec<ProviderPluginCatalog> {
    let alpha = |on: bool| {
        installed(
            entry(
                "alpha@mkt",
                vec![
                    if on {
                        PluginAction::Disable { scope: USER }
                    } else {
                        PluginAction::Enable { scope: USER }
                    },
                    PluginAction::Uninstall { scope: USER },
                ],
            ),
            USER,
            on,
        )
    };
    vec![
        catalog(
            "claude",
            None,
            vec![
                alpha(true),
                installed(
                    entry("delta@other", vec![PluginAction::Disable { scope: USER }]),
                    USER,
                    true,
                ),
            ],
        ),
        catalog("user", None, vec![alpha(false)]),
        catalog(
            "claude",
            Some(ROOT),
            vec![installed(
                entry(
                    "beta@mkt",
                    vec![
                        PluginAction::Disable { scope: PROJECT },
                        PluginAction::Uninstall { scope: PROJECT },
                    ],
                ),
                PROJECT,
                true,
            )],
        ),
        catalog(
            "user",
            Some(ROOT),
            vec![entry(
                "beta@mkt",
                vec![PluginAction::Install { scope: PROJECT }],
            )],
        ),
    ]
}

fn studio(settings: Settings, providers: ServerEvent, cx: &mut TestAppContext) -> ScriptedHost {
    let host = ScriptedHost::remote("studio", "Studio", cx);
    host.push(Topic::Settings, ServerEvent::SettingsSnapshot(settings));
    host.seed_index(
        vec![project_at("tcode", std::path::Path::new(ROOT))],
        Vec::new(),
    );
    host.push(Topic::Providers, providers);
    host
}

fn open_plugins(
    settings: Settings,
    catalogs: Vec<ProviderPluginCatalog>,
    cx: &mut TestAppContext,
) -> (ScriptedHost, &mut VisualTestContext) {
    let (host, _, cx) = open_settings("plugins", settings, providers(catalogs), cx);
    (host, cx)
}

fn open_settings<'a>(
    section: &'static str,
    settings: Settings,
    providers: ServerEvent,
    cx: &'a mut TestAppContext,
) -> (
    ScriptedHost,
    Entity<SettingsPage>,
    &'a mut VisualTestContext,
) {
    let host = studio(settings, providers, cx);
    let window_state = cx.new(|_| WindowState::default());
    let page_store = host.store.clone();
    let (page, cx) = crate::test_client::add_root_view(cx, |window, cx| {
        cx.new(|cx| {
            let mut page = SettingsPage::new(page_store, window_state, window, cx);
            page.open_section(section, cx);
            page
        })
    });
    resize(cx, 1400., 1600.);
    cx.run_until_parked();
    draw(cx);
    (host, page, cx)
}

fn listing(on: &[(&str, bool)]) -> ServerEvent {
    let ServerEvent::ProvidersReplaced(mut status) = providers(catalogs()) else {
        unreachable!();
    };
    status.tcode_plugins = on
        .iter()
        .map(|(id, on)| tcode_protocol::TcodePluginStatus {
            id: (*id).into(),
            on: *on,
        })
        .collect();
    ServerEvent::ProvidersReplaced(status)
}

fn patches(host: &ScriptedHost, cx: &mut VisualTestContext) -> Vec<SettingsPatch> {
    take_commands(host, cx)
        .into_iter()
        .filter_map(|command| match command {
            Command::PatchSettings { patch } => Some(patch),
            _ => None,
        })
        .collect()
}

fn switched(id: &str, enabled: Option<bool>) -> SettingsPatch {
    SettingsPatch::TcodePlugin {
        id: id.into(),
        enabled,
    }
}

fn draw(cx: &mut VisualTestContext) {
    draw_ticks(cx, 2);
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    click_draw(cx, selector);
    draw(cx);
}

#[gpui::test]
fn each_account_has_its_column_and_the_project_one_switch(cx: &mut TestAppContext) {
    let (host, cx) = open_plugins(settings(), catalogs(), cx);
    let listed: Vec<(String, Option<PathBuf>)> = take_commands(&host, cx)
        .into_iter()
        .filter_map(|command| match command {
            Command::RefreshProviderPlugins { profile_id, cwd } => Some((profile_id, cwd)),
            _ => None,
        })
        .collect();
    for (profile, cwd) in [
        ("claude", None),
        ("claude", Some(ROOT)),
        ("user", None),
        ("user", Some(ROOT)),
    ] {
        let wanted = (profile.to_string(), cwd.map(PathBuf::from));
        assert!(listed.contains(&wanted), "{wanted:?} in {listed:?}");
    }

    for drawn in [
        "plugin-switch-claude-alpha@mkt",
        "plugin-switch-user-alpha@mkt",
        "plugin-switch-claude-delta@other",
        "plugin-cell-user-delta@other",
        "plugin-project-switch-project-beta@mkt",
        "plugin-ready-claude-beta@mkt",
        "plugin-ready-user-beta@mkt",
    ] {
        assert!(cx.debug_bounds(drawn).is_some(), "{drawn}");
    }
    for absent in [
        "plugin-switch-user-delta@other",
        "plugin-install-user-delta@other",
        "plugin-row-user-gamma@mkt",
    ] {
        assert!(cx.debug_bounds(absent).is_none(), "{absent}");
    }

    click("plugin-switch-user-alpha@mkt", cx);
    click("plugin-project-switch-project-beta@mkt", cx);
    click("plugin-ready-install-user-beta@mkt", cx);
    let changes: Vec<Command> = take_commands(&host, cx)
        .into_iter()
        .filter(|command| !matches!(command, Command::RefreshProviderPlugins { .. }))
        .collect();
    assert_eq!(
        changes,
        [
            Command::SetProviderPluginEnabled {
                profile_id: "user".into(),
                entry_id: "alpha@mkt".into(),
                scope: USER,
                enabled: true,
                cwd: None
            },
            Command::SetProviderPluginEnabled {
                profile_id: "claude".into(),
                entry_id: "beta@mkt".into(),
                scope: PROJECT,
                enabled: false,
                cwd: Some(ROOT.into())
            },
            Command::InstallProviderPlugin {
                profile_id: "user".into(),
                entry_id: "beta@mkt".into(),
                scope: PROJECT,
                cwd: Some(ROOT.into())
            },
        ]
    );
}

#[gpui::test]
fn an_install_runs_only_for_the_accounts_ticked(cx: &mut TestAppContext) {
    let (host, cx) = open_plugins(settings(), catalogs(), cx);
    take_commands(&host, cx);
    click("plugins-browse", cx);
    let (id, browse) = browsed(&host, cx);
    assert_eq!(
        browse,
        Query::BrowsePlugins {
            profile_ids: vec!["claude".into(), "user".into()],
            cwd: Some(ROOT.into()),
            search: String::new(),
            marketplace: None,
            limit: 50,
        }
    );
    answer_browse(&host, id, 1, cx);
    click("plugin-install-open-gamma@mkt", cx);
    draw_settled(cx);
    assert!(cx.debug_bounds("plugin-install-command-claude").is_some());
    assert!(cx.debug_bounds("plugin-install-command-user").is_none());
    click("plugin-install-confirm", cx);
    let installs = |host: &ScriptedHost, cx: &mut VisualTestContext| -> Vec<String> {
        take_commands(host, cx)
            .into_iter()
            .filter_map(|command| match command {
                Command::InstallProviderPlugin {
                    profile_id,
                    entry_id,
                    scope: USER,
                    cwd: None,
                } if entry_id == "gamma@mkt" => Some(profile_id),
                _ => None,
            })
            .collect()
    };
    assert_eq!(installs(&host, cx), ["claude"]);

    draw_settled(cx);
    click("plugin-install-open-gamma@mkt", cx);
    draw_settled(cx);
    click("plugin-install-account-user", cx);
    assert!(cx.debug_bounds("plugin-install-command-user").is_some());
    click("plugin-install-confirm", cx);
    assert_eq!(installs(&host, cx), ["claude", "user"]);
}

fn browsed(host: &ScriptedHost, cx: &mut VisualTestContext) -> (u64, Query) {
    cx.run_until_parked();
    host.queries()
        .into_iter()
        .rfind(|(_, query)| matches!(query, Query::BrowsePlugins { .. }))
        .expect("the page asked the host")
}

fn answer_browse(host: &ScriptedHost, id: u64, matched: u32, cx: &mut VisualTestContext) {
    let offer = PluginOffer {
        entry: entry("gamma@mkt", vec![PluginAction::Install { scope: USER }]),
        accounts: ["claude", "user"]
            .map(|profile_id| PluginOfferAccount {
                profile_id: profile_id.into(),
                installed: false,
                installs: vec![USER],
            })
            .into(),
    };
    host.reply_query(
        id,
        Ok(QueryResponse::Plugins(PluginPage {
            offers: vec![offer],
            matched,
            total: matched,
            marketplaces: vec![PluginMarketplaceCount {
                name: "mkt".into(),
                count: matched,
            }],
        })),
    );
    cx.run_until_parked();
    draw_settled(cx);
}

#[gpui::test]
fn browsing_asks_the_host_for_more_and_for_each_marketplace(cx: &mut TestAppContext) {
    let (host, cx) = open_plugins(settings(), catalogs(), cx);
    let asked = |host: &ScriptedHost, cx: &mut VisualTestContext| {
        let (id, query) = browsed(host, cx);
        let Query::BrowsePlugins {
            marketplace, limit, ..
        } = query
        else {
            unreachable!();
        };
        (id, marketplace, limit)
    };
    click("plugins-browse", cx);
    let (id, _, _) = asked(&host, cx);
    answer_browse(&host, id, 120, cx);

    click("plugins-browse-more", cx);
    let (id, marketplace, limit) = asked(&host, cx);
    assert_eq!((marketplace, limit), (None, 100));
    answer_browse(&host, id, 120, cx);

    click("plugins-filter-mkt", cx);
    let (id, marketplace, limit) = asked(&host, cx);
    assert_eq!((marketplace.as_deref(), limit), (Some("mkt"), 50));
    answer_browse(&host, id, 1, cx);
    assert!(cx.debug_bounds("plugins-browse-more").is_none());

    let mut changed = catalogs();
    changed[0].loading = true;
    replicate(&host, changed, cx);
    let (id, _, _) = asked(&host, cx);
    host.reply_query(
        id,
        Err(tcode_protocol::ProtocolError::new("unsupported", "unknown")),
    );
    cx.run_until_parked();
    draw(cx);
    click("plugins-browse-retry", cx);
    let (id, _, _) = asked(&host, cx);
    answer_browse(&host, id, 1, cx);
    assert!(
        cx.debug_bounds("plugin-install-open-gamma@mkt").is_some(),
        "the retry lists again"
    );
}

#[gpui::test]
fn destructive_challenge_lists_uninstalls_and_accept_answers_it(cx: &mut TestAppContext) {
    let mut pending = catalogs();
    pending[0].challenges.push(PluginChallenge {
        op_id: RuntimeOperationId(7),
        profile_id: "claude".into(),
        entry_id: "mkt".into(),
        kind: PluginChallengeKind::ConfirmDestructive {
            uninstalls: vec!["alpha@mkt".into(), "beta@mkt".into()],
        },
        native_text: None,
    });
    let (host, cx) = open_plugins(settings(), pending.clone(), cx);
    assert!(
        cx.debug_bounds("plugin-challenge-uninstall-alpha@mkt")
            .is_some()
    );
    assert!(
        cx.debug_bounds("plugin-challenge-uninstall-beta@mkt")
            .is_some()
    );
    take_commands(&host, cx);

    click("plugin-challenge-accept", cx);
    let answers: Vec<Command> = take_commands(&host, cx)
        .into_iter()
        .filter(|command| matches!(command, Command::ResolvePluginChallenge { .. }))
        .collect();
    assert_eq!(
        answers,
        [Command::ResolvePluginChallenge {
            op_id: RuntimeOperationId(7),
            accept: true
        }]
    );
    replicate(&host, pending, cx);
    assert!(cx.debug_bounds("plugin-challenge-accept").is_none());
}

#[gpui::test]
fn an_older_host_keeps_the_visualize_row_in_control(cx: &mut TestAppContext) {
    let (host, page, cx) = open_settings("control", settings(), providers(catalogs()), cx);
    click("visualize-enabled", cx);
    assert_eq!(patches(&host, cx), [SettingsPatch::VisualizeEnabled(false)]);

    page.update(cx, |page, cx| page.open_section("plugins", cx));
    draw(cx);
    assert!(cx.debug_bounds("plugins-tab-claude").is_some());
    assert!(cx.debug_bounds("plugins-tab-tcode").is_none());
    assert!(
        cx.debug_bounds("plugins-refresh").is_some(),
        "the first harness's page is shown"
    );
}

#[gpui::test]
fn listing_plugins_moves_visualize_from_control_to_the_default_tcode_tab(cx: &mut TestAppContext) {
    let (_host, page, cx) = open_settings(
        "plugins",
        settings(),
        listing(&[("visualize", true), ("terminal", true)]),
        cx,
    );
    assert!(
        cx.debug_bounds("tcode-plugin-visualize").is_some(),
        "the first tab is the one shown"
    );
    click("plugins-tab-claude", cx);
    assert!(cx.debug_bounds("plugins-refresh").is_some());
    assert!(cx.debug_bounds("tcode-plugin-visualize").is_none());

    page.update(cx, |page, cx| page.open_section("control", cx));
    draw(cx);
    assert!(cx.debug_bounds("control-enabled").is_some());
    assert!(cx.debug_bounds("visualize-enabled").is_none());
}

#[gpui::test]
fn the_tcode_row_opens_its_page(cx: &mut TestAppContext) {
    let host = studio(settings(), listing(&[("terminal", true)]), cx);
    let store = host.store.clone();
    let window_state = cx.new(|_| WindowState::default().with_compact(true));
    let (_, cx) = crate::test_client::add_root_view(cx, |window, cx| {
        cx.new(|cx| PluginsSettingsPanel::new(store, window_state, ScrollHandle::new(), window, cx))
    });
    crate::test_frames::resize_phone(cx);
    draw(cx);
    assert!(cx.debug_bounds("tcode-plugin-terminal").is_none());
    click("plugins-tcode", cx);
    assert!(cx.debug_bounds("tcode-plugin-terminal").is_some());
    click("plugins-back", cx);
    assert!(cx.debug_bounds("plugins-tcode").is_some());
}

#[gpui::test]
fn a_plugin_switch_sends_its_patch(cx: &mut TestAppContext) {
    let (host, _, cx) = open_settings(
        "plugins",
        settings(),
        listing(&[("visualize", true), ("terminal", true)]),
        cx,
    );
    assert!(cx.debug_bounds("reset-tcode-plugin-visualize").is_none());
    click("tcode-plugin-visualize", cx);
    click("tcode-plugin-terminal", cx);
    assert_eq!(
        patches(&host, cx),
        [
            switched("visualize", Some(false)),
            switched("terminal", Some(false))
        ]
    );

    let mut stored = settings();
    stored.visualize.enabled = false;
    stored.tcode_plugins.insert("terminal".into(), false);
    host.push(Topic::Settings, ServerEvent::SettingsSnapshot(stored));
    host.push(
        Topic::Providers,
        listing(&[("visualize", false), ("terminal", false)]),
    );
    draw_settled(cx);
    click("reset-tcode-plugin-visualize", cx);
    click("reset-tcode-plugin-terminal", cx);
    assert_eq!(
        patches(&host, cx),
        [switched("visualize", None), switched("terminal", None)]
    );
}

#[gpui::test]
fn a_plugin_this_client_does_not_know_can_still_be_switched(cx: &mut TestAppContext) {
    let (host, _, cx) = open_settings("plugins", settings(), listing(&[("later", true)]), cx);
    click("tcode-plugin-later", cx);
    assert_eq!(patches(&host, cx), [switched("later", Some(false))]);
}

#[gpui::test]
fn the_terminal_row_says_when_it_follows_control(cx: &mut TestAppContext) {
    let (host, _, cx) = open_settings(
        "plugins",
        settings(),
        listing(&[("visualize", true), ("terminal", true)]),
        cx,
    );
    assert!(cx.debug_bounds("tcode-plugin-terminal-note").is_some());
    assert!(cx.debug_bounds("tcode-plugin-visualize-note").is_none());

    let mut stored = settings();
    stored.tcode_plugins.insert("terminal".into(), true);
    host.push(Topic::Settings, ServerEvent::SettingsSnapshot(stored));
    draw(cx);
    assert!(cx.debug_bounds("tcode-plugin-terminal").is_some());
    assert!(cx.debug_bounds("tcode-plugin-terminal-note").is_none());
}

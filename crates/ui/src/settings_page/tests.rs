use gpui::{TestAppContext, VisualTestContext};
use tcode_protocol::{
    ClientPayload, Command, CommandResponse, Query, QueryResponse, ServerEvent, Topic,
};

use super::*;
use crate::test_client::{ScratchDir, ScriptedHost};
use crate::test_frames::{draw, draw_settled, resize_phone};

fn capabilities(
    preview_backend: bool,
    hosting: bool,
    local_permissions: bool,
    remote_attachment: bool,
) -> SettingsCapabilities {
    SettingsCapabilities {
        preview_backend,
        hosting,
        local_permissions,
        remote_attachment,
        voice: false,
    }
}

fn mount_page(
    store: Entity<WorkspaceStore>,
    cx: &mut TestAppContext,
) -> (Entity<SettingsPage>, &mut VisualTestContext) {
    let window_state = cx.new(|_| WindowState::default());
    crate::test_client::add_root_view(cx, move |window, cx| {
        cx.new(|cx| SettingsPage::new(store, window_state, window, cx))
    })
}

#[gpui::test]
fn archived_delete_uses_response_worktree_sharing_and_preserves_the_cleanup_choice(
    cx: &mut TestAppContext,
) {
    use tcode_protocol::ArchivedSessions;
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    let host = ScriptedHost::local(cx);
    host.store
        .update(cx, |store, cx| store.show_alone("live".into(), cx));
    let (page, cx) = mount_page(host.store.clone(), cx);
    page.update(cx, |page, cx| page.select_section(Section::Archived, cx));
    cx.run_until_parked();
    let mut archived_query = None;
    for message in host.drain_outgoing() {
        match message.payload {
            ClientPayload::Query(Query::ArchivedSessions) => archived_query = Some(message.id),
            ClientPayload::Command(_) => host.ack(message.id, Ok(CommandResponse::Unit)),
            _ => {}
        }
    }
    let sessions = ["shared", "remove", "keep"]
        .into_iter()
        .map(|id| {
            let mut meta = tcode_core::project::SessionMeta::new(
                agent::ProviderKind::Codex,
                std::path::PathBuf::from(format!("/archive/worktree/{id}")),
                None,
            );
            meta.id = id.into();
            meta.title = id.into();
            meta.archived_at = Some(1);
            meta.worktree = Some(tcode_core::project::WorktreeInfo {
                root_project_path: "/archive/project".into(),
                base: "main".into(),
                branch: format!("tcode/archive/{id}"),
            });
            meta
        })
        .collect();
    host.reply_query(
        archived_query.expect("opening Archived queries the host"),
        Ok(QueryResponse::ArchivedSessions(ArchivedSessions {
            sessions,
            worktree_shared: std::collections::HashSet::from(["shared".into()]),
            revision: 0,
        })),
    );
    cx.run_until_parked();
    for (id, cleanup, remove_worktree) in [
        ("shared", false, false),
        ("remove", true, true),
        ("keep", true, false),
    ] {
        cx.update(|window, cx| {
            page.update(cx, |page, cx| {
                page.confirm_delete_archived(id, id, window, cx)
            });
            window.draw(cx).clear(cx);
            window.dispatch_action(
                Box::new(gpui_base::actions::Confirm { secondary: false }),
                cx,
            );
        });
        cx.run_until_parked();
        draw(cx);
        if cleanup {
            assert!(
                host.outgoing.is_empty(),
                "delete waits for the cleanup choice"
            );
            cx.update(|window, cx| {
                if remove_worktree {
                    window.dispatch_action(
                        Box::new(gpui_base::actions::Confirm { secondary: false }),
                        cx,
                    );
                } else {
                    window.dispatch_action(Box::new(gpui_base::actions::Cancel), cx);
                }
            });
            cx.run_until_parked();
        }
        let commands = host.commands();
        let [(req_id, ref cmd)] = commands[..] else {
            panic!("expected one delete command");
        };
        assert_eq!(
            cmd,
            &Command::DeleteSession {
                session_id: id.into(),
                remove_worktree,
            }
        );
        host.ack(req_id, Ok(CommandResponse::Unit));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn about_shows_the_hosts_storage_migration_only_while_it_runs(cx: &mut TestAppContext) {
    use tcode_protocol::{StorageMigration, Subscription};
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    let host = ScriptedHost::remote("studio", "Studio", cx);
    let (page, cx) = mount_page(host.store.clone(), cx);
    let follows = |subscribe: bool| {
        host.drain_outgoing()
            .into_iter()
            .find_map(|msg| match msg.payload {
                ClientPayload::Subscribe(Subscription {
                    topic: Topic::StorageMigration,
                    ..
                }) if subscribe => Some(msg.id),
                ClientPayload::Unsubscribe(Subscription {
                    topic: Topic::StorageMigration,
                    ..
                }) if !subscribe => Some(msg.id),
                _ => None,
            })
    };
    let send = |request_id, migration| match request_id {
        Some(id) => host.push_req(
            id,
            Topic::StorageMigration,
            ServerEvent::StorageMigrationReplaced(migration),
        ),
        None => host.push(
            Topic::StorageMigration,
            ServerEvent::StorageMigrationReplaced(migration),
        ),
    };
    let shown = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        draw_settled(cx);
        cx.debug_bounds("storage-migration").is_some()
    };

    page.update(cx, |page, cx| page.select_section(Section::About, cx));
    cx.run_until_parked();
    let request = follows(true).expect("About follows the migration");
    send(Some(request), None);
    assert!(!shown(cx), "no card while no migration runs");

    send(
        None,
        Some(StorageMigration {
            moved: 30,
            total: 120,
            waiting_for_space: false,
        }),
    );
    assert!(shown(cx), "a card while the host moves threads");

    send(None, None);
    assert!(!shown(cx), "the card leaves once the move is done");

    cx.update(|window, _| window.activate_window());
    page.update(cx, |page, cx| page.select_section(Section::Threads, cx));
    cx.run_until_parked();
    assert!(follows(false).is_some(), "only About follows it");
}

#[gpui::test]
fn about_shows_the_hosts_disk_usage_and_keeps_it_while_measuring_again(cx: &mut TestAppContext) {
    use agent::ProviderKind;
    use tcode_protocol::{
        AccountDiskUsage, DiskUsage, DiskUsageState, ProviderDiskUsage, Subscription,
        TcodeDiskUsage,
    };
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    let host = ScriptedHost::remote("studio", "Studio", cx);
    let (page, cx) = mount_page(host.store.clone(), cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let send = |request_id: Option<u64>, state| {
        let ev = ServerEvent::DiskUsageReplaced(state);
        match request_id {
            Some(id) => host.push_req(id, Topic::DiskUsage, ev),
            None => host.push(Topic::DiskUsage, ev),
        }
    };
    let shown = |cx: &mut VisualTestContext, selectors: &[&'static str]| {
        cx.run_until_parked();
        draw_settled(cx);
        selectors
            .iter()
            .filter(|selector| cx.debug_bounds(selector).is_some())
            .copied()
            .collect::<Vec<_>>()
    };
    let account = |profile_id: &str, dir: &str, bytes| AccountDiskUsage {
        profile_id: profile_id.into(),
        dirs: vec![dir.into()],
        bytes,
        parts: Vec::new(),
    };
    let usage = DiskUsage {
        measured_at: 0,
        tcode: TcodeDiskUsage {
            dir: "~/.tcode".into(),
            conversations: 40 << 30,
            images: 70 << 20,
            worktrees: 0,
            other: 5 << 20,
        },
        providers: vec![
            ProviderDiskUsage {
                provider: ProviderKind::Codex,
                bytes: 30 << 30,
                accounts: vec![account("codex", "~/.codex", 30 << 30)],
            },
            ProviderDiskUsage {
                provider: ProviderKind::ClaudeCode,
                bytes: 6 << 30,
                accounts: vec![
                    account("claude", "~/.claude", 6 << 30),
                    account("work", "~/.tcode/profile-homes/work", 10 << 20),
                ],
            },
        ],
    };
    let selectors = [
        "disk-usage-measuring",
        "disk-usage-remeasuring",
        "disk-usage-tcode",
        "disk-usage-tcode-conversations",
        "disk-usage-tcode-worktrees",
        "disk-usage-provider-codex",
        "disk-usage-provider-claude",
        "disk-usage-provider-pi",
    ];

    page.update(cx, |page, cx| page.select_section(Section::About, cx));
    cx.run_until_parked();
    let request = host
        .drain_outgoing()
        .into_iter()
        .find_map(|msg| match msg.payload {
            ClientPayload::Subscribe(Subscription {
                topic: Topic::DiskUsage,
                ..
            }) => Some(msg.id),
            _ => None,
        })
        .expect("About follows the disk usage");
    send(
        Some(request),
        DiskUsageState {
            last: None,
            measuring: true,
        },
    );
    assert_eq!(shown(cx, &selectors), ["disk-usage-measuring"]);

    send(
        None,
        DiskUsageState {
            last: Some(usage.clone()),
            measuring: false,
        },
    );
    let rows = [
        "disk-usage-tcode",
        "disk-usage-tcode-conversations",
        "disk-usage-tcode-worktrees",
        "disk-usage-provider-codex",
        "disk-usage-provider-claude",
    ];
    assert_eq!(shown(cx, &selectors), rows);

    send(
        None,
        DiskUsageState {
            last: Some(usage),
            measuring: true,
        },
    );
    assert_eq!(
        shown(cx, &selectors),
        [&["disk-usage-remeasuring"][..], &rows[..]].concat()
    );
}

#[gpui::test]
fn about_acts_on_the_hosts_own_tcode_update(cx: &mut TestAppContext) {
    use tcode_protocol::{
        ProvidersStatus, TcodeUpdateStatus, UpdateMode, UpdateProgress, UpdateWay,
    };
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    let offered = |state: Option<&str>| TcodeUpdateStatus {
        current: "0.6.3".into(),
        latest: Some("0.6.4".into()),
        update_available: true,
        way: UpdateWay::new(UpdateMode::InPlace),
        progress: state.map(UpdateProgress::new),
        ..Default::default()
    };
    let ready = Some(UpdateProgress::READY);
    for (protocol, status, button, sent) in [
        (
            41,
            TcodeUpdateStatus::default(),
            "tcode-check-machine",
            Command::CheckProviderVersions,
        ),
        (
            42,
            TcodeUpdateStatus::default(),
            "tcode-check-machine",
            Command::CheckTcodeUpdate,
        ),
        (
            42,
            offered(None),
            "tcode-download-machine",
            Command::DownloadTcodeUpdate,
        ),
        (
            42,
            offered(ready),
            "tcode-install-machine",
            Command::ApplyTcodeUpdate { idle: false },
        ),
        (
            42,
            offered(ready),
            "tcode-install-when-idle-machine",
            Command::ApplyTcodeUpdate { idle: true },
        ),
        (
            42,
            offered(Some(UpdateProgress::WAITING)),
            "tcode-install-machine",
            Command::ApplyTcodeUpdate { idle: false },
        ),
    ] {
        let host = ScriptedHost::remote_at(protocol, cx);
        let (page, cx) = mount_page(host.store.clone(), cx);
        host.push(
            Topic::Providers,
            ServerEvent::ProvidersReplaced(Box::new(ProvidersStatus {
                tcode_update: status,
                ..Default::default()
            })),
        );
        page.update(cx, |page, cx| page.select_section(Section::About, cx));
        cx.run_until_parked();
        draw_settled(cx);
        host.drain_outgoing();
        let place = cx.debug_bounds(button).expect(button);
        cx.simulate_click(place.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let commands: Vec<_> = host
            .commands()
            .into_iter()
            .map(|(_, command)| command)
            .collect();
        assert_eq!(commands, [sent], "{protocol} {button}");
    }
}

struct CompactSettingsProbe {
    page: Entity<SettingsPage>,
}

impl Render for CompactSettingsProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.page
            .update(cx, |page, cx| page.render_compact_list(cx))
    }
}

#[gpui::test]
fn settings_list_what_belongs_to_the_chosen_machine_or_this_device(cx: &mut TestAppContext) {
    let host = ScriptedHost::local(cx);
    let store = host.store.clone();
    let window_state = cx.new(|_| WindowState::default().with_compact(true));
    let (probe, cx) = cx.add_window_view(|window, cx| {
        let page = cx.new(|cx| SettingsPage::new(store.clone(), window_state.clone(), window, cx));
        CompactSettingsProbe { page }
    });
    resize_phone(cx);
    let of_the_device = ["settings-nav-general"];
    let of_the_machine = [
        "settings-nav-remote",
        "settings-nav-group",
        "settings-nav-spaces",
        "settings-nav-threads",
        "settings-nav-computer-use",
        "settings-nav-about",
    ];
    for (remote, chosen, device, machine) in [
        (false, None, true, true),
        (true, None, false, true),
        (true, Some(HostKey::Local), true, false),
    ] {
        window_state.update(cx, |state, _| state.settings_host = chosen.clone());
        probe.update(cx, |probe, cx| {
            probe.page.update(cx, |page, cx| {
                page.capabilities = capabilities(false, !remote, false, remote);
                cx.notify();
            });
            cx.notify();
        });
        draw(cx);
        for (sections, listed) in [
            (&of_the_device[..], device),
            (&of_the_machine[..], machine),
            (&["settings-nav-browser"][..], false),
        ] {
            for section in sections {
                assert_eq!(
                    cx.debug_bounds(section).is_some(),
                    listed,
                    "{section} with remote {remote} and {chosen:?} chosen"
                );
            }
        }
    }

    window_state.update(cx, |state, cx| {
        state.enter_workspace(cx);
        state.open_settings(cx);
        state.go(crate::window_state::Destination::SettingsSection, cx);
    });
    probe.update(cx, |probe, cx| {
        probe
            .page
            .update(cx, |page, cx| page.open_section("browser", cx))
    });
    cx.run_until_parked();
    assert_eq!(
        window_state.read_with(cx, |state, _| state.destination()),
        crate::window_state::Destination::Settings
    );
}

#[gpui::test]
fn the_activity_list_pages_and_filters_through_the_host(cx: &mut TestAppContext) {
    use tcode_protocol::{
        ControlActivityEntry, ControlActivityFilter, ControlActivityPage, ControlActivityThread,
    };
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    let host = ScriptedHost::local(cx);
    let (page, cx) = mount_page(host.store.clone(), cx);
    cx.simulate_resize(gpui::size(px(1024.), px(3000.)));
    let asked = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        host.queries()
            .into_iter()
            .filter_map(|(id, q)| match q {
                Query::ControlActivity { limit, filter } => Some((id, limit, filter)),
                _ => None,
            })
            .next_back()
            .expect("the page asked the host")
    };
    let answer = |id, total, cx: &mut VisualTestContext| {
        let entry = ControlActivityEntry {
            target_thread_id: "target".into(),
            target_title: "Target".into(),
            at: 1,
            action: agent::test_support::control_action("actor", "Actor", "send_message"),
        };
        host.reply_query(
            id,
            Ok(QueryResponse::ControlActivity(ControlActivityPage {
                entries: vec![entry],
                total,
                threads: vec![ControlActivityThread {
                    id: "target".into(),
                    title: "Target".into(),
                }],
                actions: vec!["send_message".into()],
            })),
        );
        cx.run_until_parked();
        draw_settled(cx);
    };

    page.update(cx, |page, cx| page.select_section(Section::Control, cx));
    draw(cx);
    let (id, limit, filter) = asked(cx);
    assert_eq!((limit, &filter), (50, &ControlActivityFilter::default()));

    answer(id, 1, cx);
    assert!(
        cx.debug_bounds("control-activity-more").is_none(),
        "every match is listed"
    );

    let refresh = cx.debug_bounds("control-activity-refresh").unwrap();
    cx.simulate_click(refresh.center(), Default::default());
    let (id, ..) = asked(cx);
    answer(id, 60, cx);
    let more = cx
        .debug_bounds("control-activity-more")
        .expect("more match");
    cx.simulate_click(more.center(), Default::default());
    let (id, limit, _) = asked(cx);
    assert_eq!(limit, 100);
    answer(id, 60, cx);

    let thread = cx.debug_bounds("control-activity-thread").unwrap();
    cx.simulate_click(thread.center(), Default::default());
    draw_settled(cx);
    let option = cx
        .debug_bounds("control-activity-thread-Target")
        .expect("the log's threads are offered");
    cx.simulate_click(option.center(), Default::default());
    let (_, limit, filter) = asked(cx);
    assert_eq!(limit, 50, "a filter starts over at the first page");
    assert_eq!(filter.thread_id.as_deref(), Some("target"));
}

#[gpui::test]
fn network_settings_are_shown_only_to_hosts_that_understand_them(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    for (protocol, shown) in [(42, false), (43, true)] {
        let host = ScriptedHost::remote_at(protocol, cx);
        host.seed_settings(tcode_core::settings::Settings::default());
        let (page, cx) = mount_page(host.store.clone(), cx);
        page.update(cx, |page, cx| page.select_section(Section::Network, cx));
        cx.run_until_parked();
        draw_settled(cx);
        assert_eq!(
            cx.debug_bounds("settings-network-proxy-row").is_some(),
            shown,
            "{protocol}"
        );
    }
}

#[gpui::test]
fn terminal_settings_use_the_selected_hosts_shells_and_save_only_on_apply(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let old = ScriptedHost::remote_at(49, cx);
    old.seed_settings(Default::default());
    let (old_page, old_cx) = mount_page(old.store.clone(), cx);
    old_page.update(old_cx, |page, cx| page.open_section("terminal", cx));
    draw_settled(old_cx);
    assert!(old_cx.debug_bounds("settings-terminal-shell-row").is_none());
    assert!(
        !old.queries()
            .iter()
            .any(|(_, q)| *q == Query::TerminalShells)
    );

    let host = ScriptedHost::remote_at(50, cx);
    host.seed_settings(Default::default());
    let (page, cx) = mount_page(host.store.clone(), cx);
    page.update(cx, |page, cx| page.open_section("terminal", cx));
    draw_settled(cx);
    let id = host
        .queries()
        .into_iter()
        .find(|(_, q)| *q == Query::TerminalShells)
        .unwrap()
        .0;
    let path = r#""C:\Program Files\PowerShell\7\pwsh.exe""#;
    host.reply_query(
        id,
        Ok(QueryResponse::TerminalShells(
            tcode_protocol::TerminalShells {
                automatic: path.into(),
                choices: vec![path.into(), "cmd.exe".into()],
            },
        )),
    );
    draw_settled(cx);
    let picker = cx.debug_bounds("terminal-shell-picker").unwrap();
    cx.simulate_click(picker.center(), Default::default());
    draw_settled(cx);
    let option = cx.debug_bounds("terminal-shell-0").unwrap();
    cx.simulate_click(option.center(), Default::default());
    draw_settled(cx);
    let field = page.read_with(cx, |page, _| page.terminal.input.state.clone());
    assert_eq!(field.read_with(cx, |input, _| input.value()), path);
    let line = format!("{path} -NoLogo");
    cx.update(|window, cx| field.update(cx, |input, cx| input.replace_all(&line, window, cx)));
    draw_settled(cx);
    assert!(host.commands().is_empty());
    let apply = cx.debug_bounds("apply-terminal-shell").unwrap();
    cx.simulate_click(apply.center(), Default::default());
    cx.run_until_parked();
    let commands = host.commands();
    let [
        (
            id,
            Command::PatchSettings {
                patch: SettingsPatch::TerminalShell(Some(saved)),
            },
        ),
    ] = commands.as_slice()
    else {
        panic!("unexpected settings change: {commands:?}");
    };
    assert_eq!(saved, &line);
    host.seed_settings(tcode_core::settings::Settings {
        terminal_shell: Some(line),
        ..Default::default()
    });
    host.ack(*id, Ok(CommandResponse::Unit));
    draw_settled(cx);
    let reset = cx.debug_bounds("reset-terminal-shell").unwrap();
    cx.simulate_click(reset.center(), Default::default());
    cx.run_until_parked();
    assert!(matches!(
        host.commands().as_slice(),
        [(
            _,
            Command::PatchSettings {
                patch: SettingsPatch::TerminalShell(None)
            }
        )]
    ));
}

#[gpui::test]
fn network_proxy_input_starts_empty_and_sends_its_edit_and_clear(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    let host = ScriptedHost::local(cx);
    host.seed_settings(tcode_core::settings::Settings::default());
    let (page, cx) = mount_page(host.store.clone(), cx);
    page.update(cx, |page, cx| page.select_section(Section::Network, cx));
    cx.run_until_parked();
    draw_settled(cx);
    let commands = |host: &ScriptedHost| {
        host.commands()
            .into_iter()
            .map(|(_, command)| command)
            .collect::<Vec<_>>()
    };
    let proxy = page.read_with(cx, |page, cx| {
        assert_eq!(page.network_proxy_input.state.read(cx).value(), "");
        page.network_proxy_input.state.clone()
    });
    cx.update(|window, cx| {
        proxy.update(cx, |input, cx| {
            input.replace_all("http://127.0.0.1:7890", window, cx)
        });
    });
    cx.run_until_parked();
    assert!(commands(&host).is_empty());
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(proxy.read(cx), cx), cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        commands(&host),
        [Command::PatchSettings {
            patch: tcode_protocol::SettingsPatch::NetworkProxy(Some(
                "http://127.0.0.1:7890".into()
            )),
        }]
    );
    let mut saved = tcode_core::settings::Settings::default();
    saved
        .apply(SettingsPatch::NetworkProxy(Some(
            "http://127.0.0.1:7890".into(),
        )))
        .unwrap();
    host.seed_settings(saved);
    cx.run_until_parked();
    draw_settled(cx);
    let check = cx.debug_bounds("network-test-connection").unwrap();
    cx.simulate_click(check.center(), Default::default());
    cx.run_until_parked();
    let outgoing = host.drain_outgoing();
    assert_eq!(outgoing.len(), 1);
    assert_eq!(
        outgoing[0].payload,
        ClientPayload::Query(Query::TestUpdateConnection)
    );
    host.reply_query(outgoing[0].id, Ok(QueryResponse::UpdateConnectionVerified));
    cx.run_until_parked();
    cx.update(|window, cx| {
        proxy.update(cx, |input, cx| input.replace_all("", window, cx));
    });
    cx.run_until_parked();
    assert!(commands(&host).is_empty());
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(proxy.read(cx), cx), cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        commands(&host),
        [Command::PatchSettings {
            patch: tcode_protocol::SettingsPatch::NetworkProxy(None),
        }]
    );
}

#[gpui::test]
fn editable_settings_wait_for_the_host_and_then_keep_the_user_edit(cx: &mut TestAppContext) {
    let host = ScriptedHost::local(cx);
    let store = host.store.clone();
    let window_state = cx.new(|_| WindowState::default());
    let (page, cx) = cx.add_window_view(|window, cx| {
        SettingsPage::new(store.clone(), window_state.clone(), window, cx)
    });

    page.read_with(cx, |page, cx| {
        assert_eq!(
            page.home_url_input.state.read(cx).value(),
            "",
            "an unhydrated field must stay empty rather than show a local default"
        );
    });

    let mut settings = tcode_core::settings::Settings::default();
    settings.browser.home_url = Some("https://host.example".into());
    host.seed_settings(settings.clone());
    cx.run_until_parked();
    page.read_with(cx, |page, cx| {
        assert_eq!(
            page.home_url_input.state.read(cx).value(),
            "https://host.example"
        );
    });

    cx.update(|window, cx| {
        page.update(cx, |page, cx| {
            page.home_url_input.state.update(cx, |input, cx| {
                input.replace_all("https://edited", window, cx)
            });
        });
    });
    cx.run_until_parked();

    settings.browser.home_url = Some("https://elsewhere.example".into());
    host.seed_settings(settings);
    cx.run_until_parked();
    assert_eq!(
        store.read_with(cx, |store, _| store.settings().browser.home_url.clone()),
        Some("https://elsewhere.example".into())
    );

    page.read_with(cx, |page, cx| {
        assert_eq!(
            page.home_url_input.state.read(cx).value(),
            "https://edited",
            "a later snapshot must not clobber the field the user is editing"
        );
    });
}

#[gpui::test]
fn an_attachment_limit_the_field_cannot_take_shows_the_one_in_effect(cx: &mut TestAppContext) {
    use tcode_client::host::ClientHost as _;
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    cx.update(crate::test_client::init);
    let root = ScratchDir::new("attachment-limit-field");
    std::fs::create_dir_all(&root.0).unwrap();
    let device = std::rc::Rc::new(tcode_traverse::NativeClientHost::new(
        root.0.clone(),
        "phone",
    ));
    cx.update(|cx| DevicePreferences::install(device.clone(), cx));
    let host = ScriptedHost::local(cx);
    let (page, cx) = mount_page(host.store.clone(), cx);
    cx.update(|window, _| window.activate_window());
    page.update(cx, |page, cx| page.select_section(Section::General, cx));
    draw_settled(cx);
    assert!(
        cx.debug_bounds("settings-remote-attachment-limit-row")
            .is_some()
    );
    let in_effect = cx.update(|_, cx| remote_attachment_limit_value(cx));
    let field = page.read_with(cx, |page, _| {
        page.remote_attachment_limit_input.state.clone()
    });
    let type_and_leave = |typed: &str, cx: &mut gpui::VisualTestContext| {
        let row = cx
            .debug_bounds("settings-remote-attachment-limit-row")
            .expect("the limit's row is drawn");
        cx.simulate_click(
            gpui::point(row.right() - gpui::px(40.), row.center().y),
            gpui::Modifiers::default(),
        );
        draw(cx);
        cx.simulate_keystrokes("end backspace backspace backspace");
        cx.simulate_input(typed);
        draw(cx);
        cx.update(|window, cx| window.blur(cx));
        draw_settled(cx);
        (
            device
                .load_preferences()
                .unwrap()
                .remote_attachment_limit_mib,
            cx.update(|_, cx| field.read(cx).value().to_string()),
        )
    };
    assert_eq!(type_and_leave("", cx), (None, in_effect));
    assert_eq!(type_and_leave("12", cx), (Some(12), "12".to_owned()));
}

#[gpui::test]
fn starting_in_the_tray_is_offered_only_while_launch_at_login_and_the_tray_are_both_on(
    cx: &mut TestAppContext,
) {
    struct LoginItems(std::sync::atomic::AtomicBool);
    impl tcode_client::host::LaunchAtLogin for LoginItems {
        fn enabled(&self) -> bool {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn set_enabled(&self, enabled: bool) -> Result<(), String> {
            self.0.store(enabled, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let host = ScriptedHost::local(cx);
    cx.update(|cx| {
        crate::test_client::attach(
            Rc::new(crate::test_client::TestHost {
                launch_at_login: Some(std::sync::Arc::new(LoginItems(Default::default()))),
                ..Default::default()
            }),
            true,
            cx,
        );
    });
    let (page, cx) = mount_page(host.store.clone(), cx);
    page.update(cx, |page, cx| page.select_section(Section::General, cx));
    draw_settled(cx);
    let switch = |row: &'static str, cx: &mut VisualTestContext| {
        let row = cx.debug_bounds(row).expect("the switch is drawn");
        cx.simulate_click(row.center(), gpui::Modifiers::default());
        draw_settled(cx);
    };
    let offered = |cx: &mut VisualTestContext| cx.debug_bounds("start-in-tray").is_some();

    assert!(!offered(cx));
    switch("launch-at-login", cx);
    assert!(!offered(cx), "the tray is still off");
    switch("tray", cx);
    assert!(offered(cx));
    switch("launch-at-login", cx);
    assert!(!offered(cx), "Tcode no longer opens at login");
}

#[gpui::test]
fn the_glass_switch_makes_the_canvas_opaque_until_reset(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let host = ScriptedHost::local(cx);
    let device = Rc::new(crate::test_client::TestHost::default());
    let client = device.clone();
    let (page, cx) = crate::test_client::add_root_view(cx, move |window, cx| {
        let state = cx.new(|cx| {
            WindowState::for_window(gpui::WindowBackgroundAppearance::Blurred, window, cx)
        });
        DevicePreferences::install(client, cx);
        cx.new(|cx| SettingsPage::new(host.store.clone(), state, window, cx))
    });
    page.update(cx, |page, cx| page.select_section(Section::General, cx));
    draw_settled(cx);
    let click = |id: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(id).expect("the control is visible");
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        draw_settled(cx);
    };
    let opaque =
        |cx: &mut VisualTestContext| cx.update(|_, cx| crate::material::canvas(cx).a == 1.);
    assert!(!opaque(cx));
    click("glass-effect", cx);
    assert!(opaque(cx));
    assert!(device.preferences.borrow().opaque_background);
    click("reset-glass-effect", cx);
    assert!(!opaque(cx));
    assert!(!device.preferences.borrow().opaque_background);
}

#[gpui::test]
fn a_view_only_machine_says_so_in_place_of_the_controls_it_refuses(cx: &mut TestAppContext) {
    let host = ScriptedHost::unseeded(
        crate::store::WorkspaceAttachment::Remote {
            host_id: "studio".into(),
            host_name: "Studio".into(),
        },
        cx,
    );
    crate::test_client::seed_scope_reply(&host.store, &host.incoming, 1, Vec::new(), true, cx);
    let (page, cx) = mount_page(host.store.clone(), cx);
    let shown = |section: &'static str, cx: &mut VisualTestContext| {
        page.update(cx, |page, cx| page.open_section(section, cx));
        draw_settled(cx);
        (
            cx.debug_bounds("delete-confirm").is_some(),
            cx.debug_bounds("settings-unserved").is_some(),
        )
    };
    assert_eq!(shown("threads", cx), (false, true));
    assert_eq!(shown("about", cx), (false, false));
}

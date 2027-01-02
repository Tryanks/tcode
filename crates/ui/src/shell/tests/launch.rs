use super::*;

struct StaticOutbox(&'static str, fn() -> Command);

impl tcode_client::outbox::Storage for StaticOutbox {
    fn load(&self) -> Result<tcode_client::outbox::Restored, tcode_protocol::ProtocolError> {
        Ok(tcode_client::outbox::Restored {
            entries: vec![tcode_client::outbox::Entry {
                key: self.0.into(),
                command: (self.1)(),
                group: None,
            }],
            unreadable: Vec::new(),
        })
    }
    fn set_aside(&self, _: &[serde_json::Value]) -> Result<(), tcode_protocol::ProtocolError> {
        Ok(())
    }
    fn save(&self, _: &[tcode_client::outbox::Entry]) -> Result<(), tcode_protocol::ProtocolError> {
        Ok(())
    }
}

#[test]
fn pending_outbox_overrides_desktop_launch_without_a_snapshot() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    cx.with_client(crate::test_client::init);
    cx.with_client(crate::markdown::init);
    let (transport, _, _, _) = transport_pair();
    let mut saved = paired_host("pending-host", "Pending host");
    saved.addrs = vec!["127.0.0.1:48442".into()];
    let client = returning_client(
        saved,
        transport,
        Default::default(),
        true,
        Some(std::sync::Arc::new(StaticOutbox("saved-send", || {
            Command::SendTurn {
                session_id: "pending-thread".into(),
                text: "survives relaunch".into(),
                attachment_paths: Vec::new(),
            }
        }))),
    );
    attach_remote_client(client, cx);
    let (shell, cx) = open_shell_window(None, cx, |window, cx| {
        let state = cx.model(|_| WindowState::default());
        AppShell::new(state, ShellSetup::default(), window, cx)
    });
    cx.resize(fuju::Size::new(1024., 700.));
    draw(cx);
    store_of(&shell, cx).read_with(cx, |s, cx| {
        assert_eq!(s.remote_host_name(), Some("Pending host"));
        assert!(s.is_thread_open("pending-thread"));
        assert!(!s.chat_loading_for(Some("pending-thread"), cx));
        assert_eq!(
            s.delivery_messages_for(Some("pending-thread"), cx)[0].1,
            "survives relaunch"
        );
        assert!(s.sidebar_sessions().is_empty());
    });
    assert!(bound("pending-delivery-bubble", cx));
    assert!(bound("pending-thread-row", cx));
    as_mobile(cx);
    cx.resize(fuju::Size::new(393., 852.));
    let navigation = shell.read_with(cx, |s, _| s.window_state());
    navigation.update(cx, |s, cx| s.enter_workspace(cx));
    draw(cx);
    shell.read_with(cx, |s, cx| {
        assert!(s.compact(cx));
        assert_eq!(s.destination(cx), Destination::Threads);
    });
    assert!(
        bound("pending-thread-row", cx),
        "compact Threads exposes the outbox without a cached index"
    );
    navigation.update(cx, |s, cx| s.go(Destination::Thread, cx));
    draw(cx);
    assert!(bound("pending-delivery-bubble", cx));
}

#[test]
fn a_pending_delivery_shows_only_in_its_threads_pane() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    keys("secondary-d", cx);
    keys("secondary-2", cx);
    serve_thread(&host, "thread-2");
    await_restore_update(&shell, cx, |s, cx| {
        s.is_thread_open("thread-2") && !s.chat_loading_for(Some("thread-2"), cx)
    });
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-2".into())]
    );
    store_of(&shell, cx).update(cx, |s, _| {
        s.send_turn_for("thread-2".into(), "On its way".into(), Vec::new())
    });
    let pane_of = |cx: &mut Driver| {
        let bubble = bounds("pending-delivery-bubble", cx);
        shell.read_with(cx, |s, cx| {
            s.column
                .as_ref()
                .expect("attached")
                .panes(cx)
                .iter()
                .find(|p| p.read(cx).bounds().contains(bubble.center()))
                .and_then(|p| p.read(cx).session_id().map(str::to_owned))
        })
    };
    for (key, focused) in [("secondary-2", "thread-2"), ("secondary-1", "thread-1")] {
        keys(key, cx);
        await_restore_update(&shell, cx, |s, _| s.is_thread_open(focused));
        settle(cx);
        assert_eq!(
            pane_of(cx).as_deref(),
            Some("thread-2"),
            "with {focused} focused"
        );
    }
}

fn open_local(setup: ShellSetup, cx: &mut Driver) -> (Model<AppShell>, &mut Driver) {
    let (shell, cx) = open_shell_window(Some(1200.), cx, move |window, cx| {
        let state = cx.model(|_| WindowState::default());
        AppShell::new(state, setup, window, cx)
    });
    draw(cx);
    (shell, cx)
}

#[test]
fn a_browser_tab_resumes_its_thread_without_changing_the_device_preferences() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    cx.with_client(crate::test_client::init);
    let (transport, host) = MountedShell::pair();
    let transport = RefCell::new(Some(transport));
    let saved = Rc::new(RefCell::new(serde_json::Value::Null));
    let tab = saved.clone();
    let (shell, cx) = open_local(
        ShellSetup {
            local: Some(Rc::new(move |_| Ok(transport.take().unwrap()))),
            navigation: Some(NavigationStore::Window {
                saved: Some(serde_json::json!({
                    "history": ["threads","thread"],
                    "thread": {"host": "local", "session_id": "thread-a"}
                })),
                save: Rc::new(move |place| *tab.borrow_mut() = place),
            }),
            ..Default::default()
        },
        cx,
    );
    restore_index(&shell, &host, true, cx);
    assert_eq!(page_id(&shell, cx).as_deref(), Some("thread-a"));
    show(&shell, "thread-b", cx);
    cx.advance(Duration::from_millis(151));
    draw(cx);
    assert_eq!(saved.borrow()["thread"]["session_id"], "thread-b");
    assert!(
        cx.with_client(|cx| DevicePreferences::navigation(cx))
            .is_none()
    );
}

#[test]
fn a_reopened_window_is_where_the_closed_one_was() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    cx.with_client(crate::test_client::init);
    let (first, closed_host) = MountedShell::pair();
    let (second, reopened_host) = MountedShell::pair();
    let transports = Rc::new(RefCell::new(vec![first, second]));
    let local: crate::attachment::LocalTransport = {
        let transports = transports.clone();
        Rc::new(move |_| Ok(transports.borrow_mut().remove(0)))
    };
    let (closed, closed_cx) = open_local(
        ShellSetup {
            local: Some(local.clone()),
            ..Default::default()
        },
        cx,
    );
    restore_index(&closed, &closed_host, true, closed_cx);
    show(&closed, "thread-a", closed_cx);
    draw(closed_cx);
    assert_eq!(page_id(&closed, closed_cx).as_deref(), Some("thread-a"));

    closed_cx.unmount();
    closed_cx.flush();
    let place = closed.read_with(cx, |s, cx| s.current_place(cx));
    closed.update(cx, |s, cx| s.close_links(cx));

    let (reopened, reopened_cx) = open_local(
        ShellSetup {
            local: Some(local),
            reopen: Some(place),
            ..Default::default()
        },
        cx,
    );
    assert!(
        transports.borrow().is_empty(),
        "the reopened window attaches to the local host again"
    );
    restore_index(&reopened, &reopened_host, true, reopened_cx);
    reopened.read_with(reopened_cx, |s, cx| {
        assert!(!s.store(cx).unwrap().read(cx).is_remote());
        assert_eq!(
            s.page_thread(cx).map(|t| t.session_id).as_deref(),
            Some("thread-a")
        );
    });
}

#[test]
fn a_saved_read_receipt_does_not_open_its_thread_at_launch() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    as_mobile(cx);
    let (shell, _, _, cx) = mount_restored_with_outbox(
        cx,
        &["threads"],
        true,
        393.,
        "plan",
        Some(std::sync::Arc::new(StaticOutbox("read-receipt", || {
            Command::MarkSessionRead {
                session_id: "thread-b".into(),
                through: 1,
            }
        }))),
    );
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.window_state.read(cx).history(), [Destination::Threads]);
        assert_ne!(
            s.page_thread(cx).map(|t| t.session_id).as_deref(),
            Some("thread-b")
        );
    });
    assert!(!bound("pending-thread-row", cx));
}

#[test]
fn a_cold_start_restores_the_thread_once_without_raising_the_keyboard() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    as_mobile(cx);
    let (shell, host, _, cx) =
        mount_restored_at_width(cx, &["hosts", "threads", "thread"], true, 393., "plan");
    assert!(
        bound("baseline-loading", cx),
        "the restored destination shows a skeleton before its Index baseline"
    );
    shell.read_with(cx, |s, cx| {
        assert_eq!(
            s.window_state.read(cx).history(),
            [Destination::Threads, Destination::Thread]
        );
        assert_eq!(
            s.page_thread(cx).map(|t| t.session_id).as_deref(),
            Some("thread-a")
        );
    });
    restore_index(&shell, &host, true, cx);
    restore_index(&shell, &host, true, cx);
    restore_status(&shell, &host, cx);
    draw(cx);
    let subscriptions = sent(&host).into_iter().filter(|p| matches!(p, ClientPayload::Subscribe(s) if s.topic == Topic::SessionEvents { session_id: "thread-a".into() })).count();
    assert_eq!(
        subscriptions, 1,
        "baseline reconciliation must not select again"
    );
    host.send([
        ev_settings(Default::default()),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_loaded(&shell, "thread-a", cx);
    draw(cx);
    shell.read_with(cx, |s, cx| {
        assert_eq!(
            s.window_state.read(cx).history().last(),
            Some(&Destination::Thread)
        )
    });
    assert_eq!(
        typed_reaches(&host, cx),
        Vec::<String>::new(),
        "a cold restore must not open the keyboard after hydration"
    );
    click("composer-card", cx);
    assert_eq!(typed_reaches(&host, cx), ["thread-a"], "a tap opens it");
}

#[test]
fn cold_start_discards_transient_settings_and_pair_pages() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    for (saved, expected) in [
        (
            vec![
                "hosts",
                "threads",
                "thread",
                "settings",
                "settings_section",
                "usage",
            ],
            vec![Destination::Threads, Destination::Thread],
        ),
        (
            vec!["hosts", "threads", "hosts", "pair"],
            vec![Destination::Threads, Destination::Hosts],
        ),
    ] {
        let (shell, _, _, cx) = mount_restored(cx, &saved, true);
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.window_state.read(cx).history(), expected)
        });
    }
}

fn restored_family(host: &MountedShell) -> u64 {
    asked(
        host,
        |query| matches!(query, tcode_protocol::Query::ThreadFamily { session_id } if session_id == "thread-a"),
    )
}

#[test]
fn a_restored_draft_stays_in_the_composer_when_the_thread_lookup_returns_empty() {
    let cx = &mut Driver::new();
    let _g = locale();
    let (shell, host, _, cx) = mount_restored(cx, &["hosts", "threads", "thread"], true);
    let mut draft = codex_meta("/project", "thread-a", 0);
    let text = "unsubmitted draft on Android";
    draft.draft_text = Some(text.into());
    restore_index_with(&shell, &host, vec![draft], cx);
    let read = restored_family(&host);
    answer_query(
        &host,
        read,
        Err(tcode_protocol::ProtocolError::new(
            "thread_not_found",
            "no thread thread-a to read",
        )),
    );
    serve_status(&host, "thread-a", true);
    host.send([
        ev_settings(Default::default()),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_loaded(&shell, "thread-a", cx);
    settle(cx);
    click("composer-card", cx);
    assert_eq!(cx.text_input().unwrap().text.as_ref(), text);
}

#[test]
fn cold_start_keeps_an_unlisted_thread_only_if_its_host_still_has_it_in_either_delivery_order() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    for (status_first, settled) in [(false, false), (true, false), (false, true), (true, true)] {
        let (shell, host, client, cx) =
            mount_restored(cx, &["hosts", "threads", "thread", "panel"], true);
        assert!(
            bound("baseline-loading", cx),
            "the restored Panel also waits behind a skeleton"
        );
        shell.read_with(cx, |s, cx| {
            assert_eq!(
                s.window_state.read(cx).history().last(),
                Some(&Destination::Panel)
            )
        });
        if status_first {
            restore_status(&shell, &host, cx);
        }
        restore_index(&shell, &host, false, cx);
        let read = restored_family(&host);
        let family = if settled {
            let mut meta = codex_meta("/project", "thread-a", 0);
            meta.settled_at = Some(1);
            Ok(tcode_protocol::QueryResponse::ThreadFamily(
                tcode_protocol::SessionPage {
                    sessions: vec![meta],
                    ..Default::default()
                },
            ))
        } else {
            Err(tcode_protocol::ProtocolError::new(
                "thread_not_found",
                "no thread thread-a to read",
            ))
        };
        answer_query(&host, read, family);
        let kept = if settled {
            if !status_first {
                restore_status(&shell, &host, cx);
            }
            host.send([
                ev_settings(Default::default()),
                ev_snap("thread-a", 0, Vec::new()),
            ]);
            await_loaded(&shell, "thread-a", cx);
            vec![
                Destination::Threads,
                Destination::Thread,
                Destination::Panel,
            ]
        } else {
            await_restore_update(&shell, cx, |store, _| !store.family_unread("thread-a"));
            vec![Destination::Threads]
        };
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.window_state.read(cx).history(), kept);
            assert_eq!(
                s.page_thread(cx).map(|t| t.session_id),
                settled.then(|| "thread-a".to_owned())
            );
        });
        cx.advance(Duration::from_millis(151));
        draw(cx);
        assert_eq!(
            client.load_preferences().unwrap().navigation.unwrap()["history"],
            if settled {
                serde_json::json!(["threads", "thread", "panel"])
            } else {
                serde_json::json!(["threads"])
            }
        );
    }
}

#[test]
fn a_cold_start_restores_the_saved_panel_tab() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    as_mobile(cx);
    let (saved_panel, expected_tab) = ("plan", RightTab::Plan);
    let (shell, host, client, cx) = mount_restored_at_width(
        cx,
        &["hosts", "threads", "thread", "panel"],
        true,
        393.,
        saved_panel,
    );
    restore_index(&shell, &host, true, cx);
    restore_status(&shell, &host, cx);
    assert!(
        bound("baseline-loading", cx),
        "status alone is not the conversation baseline"
    );
    host.send([
        ev_settings(tcode_core::settings::Settings {
            language: Some(crate::LANGUAGE_ENGLISH.into()),
            ..Default::default()
        }),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_loaded(&shell, "thread-a", cx);
    shell.read_with(cx, |s, cx| {
        assert_eq!(
            s.window_state.read(cx).history().last(),
            Some(&Destination::Panel)
        );
        assert_eq!(
            s.store(cx)
                .unwrap()
                .read(cx)
                .panel_state_for(Some("thread-a"))
                .right_tab,
            expected_tab
        );
    });
    cx.advance(Duration::from_millis(151));
    draw(cx);
    assert_eq!(
        client.load_preferences().unwrap().navigation.unwrap()["panel"],
        saved_panel
    );
}

#[test]
fn a_restored_thread_leaves_the_checkpoint_only_while_its_content_loads() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, client, cx) = mount_restored(cx, &["threads", "thread"], true);
    let thread = ThreadKey {
        host: remote("last-host"),
        session_id: "thread-a".into(),
    };
    let next_launch_opens = |client: &TestHost| {
        NavigationSnapshot::from_preferences(client.load_preferences().unwrap().navigation.unwrap())
            .unwrap()
            .thread
    };
    assert_eq!(next_launch_opens(&client).as_ref(), Some(&thread));
    restore_index(&shell, &host, true, cx);
    assert_eq!(
        next_launch_opens(&client).as_ref(),
        Some(&thread),
        "the host lists the thread and has sent nothing of it"
    );

    restore_status(&shell, &host, cx);
    assert_eq!(next_launch_opens(&client), None, "its content is arriving");
    host.send([
        ev_settings(Default::default()),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_loaded(&shell, "thread-a", cx);
    cx.advance(Duration::from_millis(151));
    draw(cx);
    assert_eq!(next_launch_opens(&client), Some(thread));
}

#[test]
fn navigation_is_saved_with_the_thread_and_history_and_survives_a_theme_edit() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, _, client, cx) = mount_restored(cx, &["hosts", "threads", "thread"], true);
    let store = store_of(&shell, cx);
    store.update(cx, |s, cx| s.show_thread("thread-b".into(), cx));
    cx.advance(Duration::from_millis(151));
    draw(cx);
    assert_eq!(
        client.load_preferences().unwrap().navigation.unwrap(),
        serde_json::json!({ "history": ["threads", "thread"], "thread": { "host": "last-host", "session_id": "thread-b" }, "panel": "diff" })
    );

    store.update(cx, |s, cx| s.show_thread("thread-c".into(), cx));
    ws_upd(&shell, cx, |s, cx| s.go(Destination::Settings, cx));
    cx.advance(Duration::from_millis(151));
    draw(cx);
    let navigation = client.load_preferences().unwrap().navigation.unwrap();
    assert_eq!(
        navigation["thread"],
        serde_json::json!({ "host": "last-host", "session_id": "thread-c" })
    );
    assert_eq!(
        navigation["history"],
        serde_json::json!(["threads", "thread", "settings"])
    );
    cx.update(|w, cx| DevicePreferences::set_theme(tcode_core::settings::ThemeMode::Light, w, cx));
    assert_eq!(
        client.load_preferences().unwrap().navigation,
        Some(navigation)
    );
    assert_eq!(
        client.load_preferences().unwrap().appearance,
        Some(tcode_core::settings::ThemeMode::Light)
    );
}

#[test]
fn a_wide_mobile_window_without_a_host_shows_the_empty_threads_until_one_opens() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    as_mobile(cx);
    let (shell, _host, client, cx) = mount_restored_at_width(cx, &["hosts"], false, 1024., "plan");
    let assert_on_empty_root = |cx: &mut Driver| {
        settle(cx);
        assert!(bound("no-hosts", cx), "the empty threads are the window");
        assert!(!bound("chat-route", cx), "no workspace");
        assert!(!bound("sidebar-feature-hosts", cx), "no sidebar");
        assert!(!bound("compact-back", cx), "nothing to go back to");
    };
    shell.read_with(cx, |s, cx| {
        assert!(!s.compact(cx), "1024px on a mobile build is wide");
        assert!(s.store(cx).is_none());
        assert_eq!(s.window_state.read(cx).history(), [Destination::Threads]);
    });
    assert_on_empty_root(cx);
    cx.update(|w, cx| shell.update(cx, |s, cx| assert!(!s.back(w, cx))));
    assert_on_empty_root(cx);
    click("no-hosts-machines", cx);
    settle(cx);
    assert!(bound("hosts-page", cx));
    click("compact-back", cx);
    assert_on_empty_root(cx);
    click("no-hosts-pair", cx);
    settle(cx);
    click("compact-back", cx);
    assert_on_empty_root(cx);

    let mut saved = paired_host("last-host", "Last machine");
    saved.addrs = vec!["127.0.0.1:47503".into()];
    saved.last_connected_unix = Some(1);
    client.remember_host(saved).unwrap();
    settle(cx);
    shell.read_with(cx, |s, cx| {
        assert!(s.store(cx).is_some());
        assert_eq!(s.window_state.read(cx).route(), Route::Chat);
    });
    assert!(!bound("no-hosts", cx));
    assert!(bound("sidebar-feature-hosts", cx), "the wide workspace");

    client.remove_host("last-host").unwrap();
    cx.flush();
    shell.read_with(cx, |s, cx| {
        assert!(s.store(cx).is_none());
        assert_eq!(s.window_state.read(cx).history(), [Destination::Threads]);
    });
    assert_on_empty_root(cx);
}

#[test]
fn an_older_profile_takes_its_device_preferences_from_the_host_once() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_core::settings::{Settings, SettingsPatch, SidebarLayout, ThemeMode};
    let _g = locale();
    let root = crate::store::tests::scratch_root("device-preferences-migration");
    let disk = tcode_services::store::SessionStore::open_at(root.clone()).expect("open test store");
    tcode_services::settings::SettingsStore::new(root.clone())
        .save(&Settings {
            theme_mode: ThemeMode::Dark,
            language: Some(crate::LANGUAGE_JAPANESE.into()),
            sidebar_collapsed: true,
            sidebar_layout: SidebarLayout::Grouped,
            ..Settings::default()
        })
        .expect("save host settings");
    let device = root.join("device");
    std::fs::create_dir_all(&device).unwrap();
    std::fs::write(
        device.join("mobile.json"),
        br#"{"appearance": null, "language": null, "device_name": "Old phone"}"#,
    )
    .unwrap();
    let saved = || tcode_traverse::NativeClientHost::new(device.clone(), "phone");
    let (shell, store, host, mut driver, cx) = mount_on_host(cx, disk, Some(Rc::new(saved())));
    driver.wait_until(cx, "the host's settings", |cx| {
        store.read_with(cx, |s, _| s.settings_hydrated())
    });
    draw(cx);
    let device_preferences = |cx: &mut Driver| {
        cx.update(|_, cx| {
            (
                DevicePreferences::theme(cx),
                DevicePreferences::language(cx),
                DevicePreferences::sidebar_collapsed(cx),
                DevicePreferences::sidebar_layout(cx),
            )
        })
    };
    let adopted = (
        ThemeMode::Dark,
        Some(crate::LANGUAGE_JAPANESE.to_owned()),
        true,
        SidebarLayout::Grouped,
    );
    assert_eq!(device_preferences(cx), adopted);
    let persisted = saved().load_preferences().unwrap();
    assert_eq!(
        (
            persisted.appearance,
            persisted.language.as_deref(),
            persisted.sidebar_collapsed,
            persisted.sidebar_layout,
            persisted.device_name.as_deref()
        ),
        (
            Some(ThemeMode::Dark),
            Some(crate::LANGUAGE_JAPANESE),
            Some(true),
            Some(SidebarLayout::Grouped),
            Some("Old phone")
        ),
    );
    assert!(cx.update(|_, cx| cx.theme().mode.is_dark()));
    assert_eq!(crate::i18n::locale(), crate::LANGUAGE_JAPANESE);

    let link = driver.link.clone();
    for command in [
        Command::PatchSettings {
            patch: SettingsPatch::ThemeMode(ThemeMode::Light),
        },
        Command::PatchSettings {
            patch: SettingsPatch::Language(Some(crate::LANGUAGE_SIMPLIFIED_CHINESE.into())),
        },
        Command::PatchSettings {
            patch: SettingsPatch::SidebarLayout(SidebarLayout::Flat),
        },
        Command::SetSidebarCollapsed { collapsed: false },
    ] {
        driver
            .await_with_events(cx, link.command(command))
            .expect("the host takes the old patch");
    }
    driver.wait_until(cx, "the host's new settings", |cx| {
        store.read_with(cx, |s, _| {
            let st = s.settings();
            st.theme_mode == ThemeMode::Light
                && st.language.as_deref() == Some(crate::LANGUAGE_SIMPLIFIED_CHINESE)
                && st.sidebar_layout == SidebarLayout::Flat
                && !st.sidebar_collapsed
        })
    });
    draw(cx);
    assert_eq!(device_preferences(cx), adopted);
    assert_eq!(saved().load_preferences().unwrap(), persisted);
    assert!(cx.update(|_, cx| cx.theme().mode.is_dark()));
    assert_eq!(crate::i18n::locale(), crate::LANGUAGE_JAPANESE);
    driver.shutdown(cx, &host);
    drop(shell);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn unreadable_device_files_are_reported_and_left_as_they_are() {
    let cx = &mut crate::test_frames::Driver::new();
    use crate::store::tests::scratch_root;
    use tcode_core::settings::ThemeMode;
    let _g = locale();
    let root = scratch_root("device-files-unreadable");
    let disk = tcode_services::store::SessionStore::open_at(root.clone()).expect("open test store");
    let device = root.join("device");
    std::fs::create_dir_all(&device).unwrap();
    let preferences = br#"{"appearance": "dark","#;
    let machines = br#"[{"host_id": 7}]"#;
    std::fs::write(device.join("mobile.json"), preferences).unwrap();
    std::fs::write(device.join("hosts.json"), machines).unwrap();
    let client = tcode_traverse::NativeClientHost::new(device.clone(), "phone");
    use tcode_client::host::ClientHost as _;
    let said = [
        ("mobile.json", client.load_preferences().unwrap_err()),
        ("hosts.json", client.load_hosts().unwrap_err()),
    ]
    .map(|(f, err)| {
        let s = err.to_string();
        assert!(s.contains(f), "{f} is named: {s}");
        crate::tr!("errors.file_unreadable", error = s).into_owned()
    });
    let (shell, store, host, mut driver, cx) = mount_on_host(cx, disk, Some(Rc::new(client)));
    driver.wait_until(cx, "the host's settings", |cx| {
        store.read_with(cx, |s, _| s.settings_hydrated())
    });
    draw(cx);
    expand_toasts(cx);
    for said in said {
        assert!(
            cx.bounds(&format!("toast-says-{said}")).is_some(),
            "the window says {said}"
        );
    }
    cx.update(|w, cx| DevicePreferences::set_theme(ThemeMode::Light, w, cx));
    draw(cx);
    assert!(cx.update(|_, cx| !cx.theme().mode.is_dark()));
    assert_eq!(
        std::fs::read(device.join("mobile.json")).unwrap(),
        preferences
    );
    assert_eq!(std::fs::read(device.join("hosts.json")).unwrap(), machines);
    driver.shutdown(cx, &host);
    drop(shell);
    let _ = std::fs::remove_dir_all(root);
}

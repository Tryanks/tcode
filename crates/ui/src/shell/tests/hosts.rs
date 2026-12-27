use super::*;

fn two_host_keys() -> (HostKey, HostKey) {
    (
        HostKey::Remote("host-a".into()),
        HostKey::Remote("host-b".into()),
    )
}

fn two_stores(
    shell: &Entity<AppShell>,
    cx: &VisualTestContext,
) -> (Entity<WorkspaceStore>, Entity<WorkspaceStore>) {
    (store_on(shell, "host-a", cx), store_on(shell, "host-b", cx))
}

fn panes_project(id: &str) -> tcode_core::project::Project {
    crate::store::tests::project_at(id, std::path::Path::new(PANES_CWD))
}

fn open_pane_on(
    shell: &Entity<AppShell>,
    hosts: &std::collections::HashMap<HostKey, WorkspaceHost>,
    store: &Entity<WorkspaceStore>,
    key: &HostKey,
    thread: &str,
    cx: &mut VisualTestContext,
) {
    let target = store.read_with(cx, |store, _| store.thread_key(thread));
    cx.update(|window, cx| window.dispatch_action(Box::new(OpenInNewPane(target)), cx));
    serve_and_load(shell, &hosts[key].host, thread, cx);
}

fn reject_auth(
    hosts: &std::collections::HashMap<HostKey, WorkspaceHost>,
    key: &HostKey,
    cx: &mut VisualTestContext,
) {
    hosts[key]
        .host
        .states
        .try_send(tcode_client::ConnectionState::Offline {
            reason: tcode_client::ConnectionFailure::AuthenticationRejected,
        })
        .unwrap();
    crate::test_frames::draw_settled(cx);
}

fn send_to_panes(shell: &Entity<AppShell>, texts: &[&str], cx: &mut VisualTestContext) {
    let panes = shell.read_with(cx, |shell, cx| shell.column.as_ref().unwrap().panes(cx));
    for (pane, text) in panes.iter().zip(texts) {
        type_into(pane, cx);
        cx.simulate_input(text);
        cx.simulate_keystrokes("enter");
        draw(cx);
    }
}

fn search_queries(host: &MountedShell, text: &str) -> Vec<u64> {
    std::iter::from_fn(|| host.outgoing.try_recv().ok())
        .map(|line| decode_client_line(&line).expect("client line"))
        .filter(|line| {
            matches!(
                &line.payload,
                ClientPayload::Query(tcode_protocol::Query::SearchSessionContent { query, .. })
                    if query == text
            )
        })
        .map(|line| line.id)
        .collect()
}

fn search_hits(
    session: &str,
    count: usize,
) -> Result<tcode_protocol::QueryResponse, tcode_protocol::ProtocolError> {
    Ok(tcode_protocol::QueryResponse::SessionContentHits(
        tcode_protocol::SessionContentHits {
            hits: (0..count)
                .map(|index| tcode_protocol::SessionSearchHit {
                    session_id: session.into(),
                    session_title: session.into(),
                    entry_id: format!("entry-{index}"),
                    turn: 0,
                    snippet: "a zebra".into(),
                })
                .collect(),
            truncated: false,
            unreadable: Vec::new(),
        },
    ))
}

fn send_toast(
    host: &MountedShell,
    toast: tcode_protocol::RuntimeToast,
    cx: &mut VisualTestContext,
) {
    host.send1(
        Topic::RuntimeEvents,
        ServerEvent::Runtime(tcode_protocol::RuntimeNotification::Toast(toast)),
    );
    draw(cx);
    cx.run_until_parked();
    draw(cx);
}

#[gpui::test]
fn a_host_refused_or_gone_leaves_a_panes_conversation_and_re_pairing_restores_it(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, client, cx) = mount_workspace(cx, two_hosts(), Default::default(), 1600.);
    cx.update(|_, cx| {
        crate::shortcut::init(cx);
        DevicePreferences::set_sidebar_layout(tcode_core::settings::SidebarLayout::Grouped, cx)
    });
    let (key_a, key_b) = two_host_keys();
    assert_eq!(linked(&shell, cx), [key_a.clone(), key_b.clone()]);
    let (a, b) = two_stores(&shell, cx);
    hosts[&key_a].come_up(&a, Vec::new(), None, cx);
    hosts[&key_b].come_up(&b, Vec::new(), None, cx);
    hosts[&key_a].host.send([panes_index(&[])]);
    a.update(cx, |s, cx| s.show_thread("thread-1".into(), cx));
    serve_and_load(&shell, &hosts[&key_a].host, "thread-1", cx);
    open_pane_on(&shell, &hosts, &b, &key_b, "thread-2", cx);
    let [pane_a, pane_b]: [Entity<ThreadPanel>; 2] = shell
        .read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx))
        .try_into()
        .expect("two panes");
    let chat_a = pane_a.read_with(cx, |p, _| p.chat());
    type_into(&pane_a, cx);
    cx.simulate_input("half a thought");
    draw(cx);
    let link_a = a.read_with(cx, |s, _| s.connection_state());
    let _ = sent(&hosts[&key_a].host);
    let a_unchanged = |cx: &mut VisualTestContext| {
        assert_eq!(store_of(&shell, cx), a, "the column stays on A");
        assert_eq!(
            pane_a.read_with(cx, |p, cx| p.thread(cx)),
            Some(a.read_with(cx, |s, _| s.thread_key("thread-1")))
        );
        assert_eq!(pane_a.read_with(cx, |p, _| p.chat()), chat_a);
        assert!(a.read_with(cx, |s, cx| s.is_thread_open("thread-1")
            && !s.chat_loading_for(Some("thread-1"), cx)));
        assert_eq!(a.read_with(cx, |s, _| s.connection_state()), link_a);
        assert_eq!(sent(&hosts[&key_a].host), Vec::new(), "A hears nothing");
    };

    reject_auth(&hosts, &key_b, cx);
    let again = bounds("host-pair-again-host-b", cx);
    a_unchanged(cx);
    assert_eq!(
        shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx)),
        [pane_a.clone(), pane_b.clone()],
        "B's pane stays"
    );
    assert_eq!(
        pane_b.read_with(cx, |p, cx| p.thread(cx)),
        Some(b.read_with(cx, |s, _| s.thread_key("thread-2")))
    );

    let paired_again = WorkspaceHost::offer(&client, "host-b", cx);
    cx.simulate_click(again.center(), Default::default());
    pair_with(&shell, &client, saved_machine("host-b", true), cx);
    assert_eq!(linked(&shell, cx), [key_a.clone(), key_b.clone()]);
    let b = store_on(&shell, "host-b", cx);
    paired_again.come_up(&b, Vec::new(), None, cx);
    settle(cx);
    assert!(!bound("host-pair-again-host-b", cx));
    assert!(b.read_with(cx, |s, _| s.connection_state().is_connected()));
    a_unchanged(cx);

    cx.update(|w, cx| shell.update(cx, |s, cx| s.leave_host(&key_b, w, cx)));
    settle(cx);
    a_unchanged(cx);
    assert_eq!(
        shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().all_panes(cx)),
        std::slice::from_ref(&pane_a),
        "B's pane has gone"
    );
    type_into(&pane_a, cx);
    keys("enter", cx);
    draw(cx);
    assert_eq!(
        turns_sent(&hosts[&key_a].host),
        [("thread-1".to_owned(), "half a thought".to_owned())],
        "the half-written message is still A's"
    );
}

#[gpui::test]
fn park_and_reconnect_reach_every_host(cx: &mut TestAppContext) {
    use tcode_client::recovery::Wake;
    let _g = locale();
    let (shell, hosts, _client, cx) = mount_workspace(cx, two_hosts(), Default::default(), 393.);
    for wake in [Wake::Park, Wake::Reconnect] {
        shell.read_with(cx, |s, _| s.wake_connection(wake.clone()));
        for host in ["host-a", "host-b"] {
            assert_eq!(
                hosts[&remote(host)].wakes.try_recv(),
                Ok(wake.clone()),
                "{host}"
            );
        }
    }
}

#[gpui::test]
fn only_the_columns_host_offers_and_accepts_drafts(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, hosts, _, cx) = mount_workspace(cx, two_hosts(), Default::default(), 1200.);
    cx.update(|_, cx| crate::shortcut::init(cx));
    let drafted = |host: &WorkspaceHost| -> Vec<String> {
        sent(&host.host)
            .into_iter()
            .filter_map(|p| match p {
                ClientPayload::Command(Command::StartDraft { project_id, .. }) => Some(project_id),
                _ => None,
            })
            .collect()
    };
    let (key_a, key_b) = two_host_keys();
    let (a, b) = two_stores(&shell, cx);
    hosts[&key_a].come_up(&a, vec![panes_project("on-a")], Some("on-a"), cx);
    hosts[&key_b].come_up(&b, vec![panes_project("on-b")], Some("on-b"), cx);
    assert_eq!(drafted(&hosts[&key_a]), ["on-a"]);
    assert_eq!(drafted(&hosts[&key_b]), Vec::<String>::new());

    a.update(cx, |s, cx| s.start_scratch_draft(cx));
    let mut meta = codex_meta(PANES_CWD, "thread-1", 0);
    meta.project_id = Some("on-b".into());
    hosts[&key_b]
        .host
        .send([ev_index(vec![meta], vec![panes_project("on-b")])]);
    serve_thread(&hosts[&key_b].host, "thread-1");
    b.update(cx, |s, cx| s.show_thread("thread-1".into(), cx));
    heard(&hosts[&key_b], cx);
    assert_eq!(
        shell.read_with(cx, |s, cx| s.page_thread(cx)),
        Some(ThreadKey {
            host: key_b.clone(),
            session_id: "thread-1".into()
        })
    );
    ack_draft(&hosts[&key_a].host, "late");
    cx.run_until_parked();
    settle(cx);
    assert_eq!(store_of(&shell, cx), b, "late draft leaves column on B");
    assert!(!a.read_with(cx, |s, _| s.is_thread_open("late")));
    let _ = sent(&hosts[&key_a].host);
    let _ = sent(&hosts[&key_b].host);

    keys("secondary-d", cx);
    draw(cx);
    assert_eq!(drafts_asked(&hosts[&key_b]), [Some("on-b".to_owned())]);
    assert_eq!(drafts_asked(&hosts[&key_a]), Vec::<Option<String>>::new());
}

#[gpui::test]
fn a_cold_start_reopens_the_thread_on_the_host_it_showed(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, hosts, _client, cx) = mount_workspace(
        cx,
        two_hosts(),
        tcode_client::host::ClientPreferences {
            navigation: Some(
                serde_json::json!({ "history": ["threads", "thread"], "thread": { "host": "host-b", "session_id": "thread-2" }, "panel": "diff" }),
            ),
            ..Default::default()
        },
        393.,
    );
    let (key_a, key_b) = two_host_keys();
    let thread = ThreadKey {
        host: key_b.clone(),
        session_id: "thread-2".into(),
    };
    assert_eq!(linked(&shell, cx), [key_a.clone(), key_b.clone()]);
    let (a, b) = two_stores(&shell, cx);
    assert_eq!(store_of(&shell, cx), b, "the column is on B");
    let restored = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, cx| {
            assert_eq!(
                s.window_state.read(cx).history(),
                [Destination::Threads, Destination::Thread]
            );
            assert_eq!(s.page_thread(cx), Some(thread.clone()));
        })
    };
    restored(cx);

    hosts[&key_a].come_up(&a, vec![panes_project("on-a")], Some("on-a"), cx);
    let on_b = &hosts[&key_b].host;
    crate::store::tests::seed_full_scope(&b, &on_b.incoming, Vec::new(), cx);
    let (index, ServerEvent::IndexSnapshot(mut listed)) = panes_index(&[]) else {
        unreachable!("an index")
    };
    listed.projects = vec![panes_project("on-b")];
    on_b.send([
        ev_settings(tcode_core::settings::Settings {
            last_project_id: Some("on-b".into()),
            ..Default::default()
        }),
        (index, ServerEvent::IndexSnapshot(listed)),
    ]);
    serve_thread(on_b, "thread-2");
    on_b.states
        .try_send(tcode_client::ConnectionState::Connected { path: None })
        .unwrap();
    await_loaded(&shell, "thread-2", cx);
    restored(cx);

    let to_b = sent(on_b);
    assert_eq!(
        to_b.iter().filter(|p| matches!(p, ClientPayload::Subscribe(s) if s.topic == Topic::SessionEvents { session_id: "thread-2".into() })).count(),
        1,
        "B is asked for the thread once"
    );
    assert!(
        !to_b.iter().any(|p| matches!(
            p,
            ClientPayload::Command(Command::StartDraft { .. } | Command::StartScratchDraft)
        )),
        "B is asked for no draft"
    );
    let to_a = sent(&hosts[&key_a].host);
    for p in &to_a {
        assert!(
            !matches!(p, ClientPayload::Command(_)),
            "A is asked to do nothing: {p:?}"
        );
    }
    assert!(
        !to_a.iter().any(|p| matches!(p, ClientPayload::Subscribe(s) if matches!(s.topic, Topic::SessionEvents { .. } | Topic::SessionStatus { .. }))),
        "A is asked for no thread"
    );
    assert!(a.read_with(cx, |s, _| s.open_threads().is_empty()));
}

#[gpui::test]
fn pairing_switches_to_the_paired_group_standalone_or_space(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, hosts, client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false)],
        Default::default(),
        1200.,
    );
    let key_solo = remote("solo");
    let solo = store_on(&shell, "solo", cx);
    hosts[&key_solo].come_up(&solo, Vec::new(), None, cx);

    let _b = WorkspaceHost::offer(&client, "host-b", cx);
    let _c = WorkspaceHost::offer(&client, "host-c", cx);
    client.remember_host(saved_machine("host-c", true)).unwrap();
    pair_with(&shell, &client, saved_machine("host-b", true), cx);
    assert_eq!(linked(&shell, cx), [remote("host-c"), remote("host-b")]);
    assert_eq!(route(&shell, cx), Route::Chat);

    let _d = WorkspaceHost::offer(&client, "host-d", cx);
    pair_with(&shell, &client, saved_machine("host-d", false), cx);
    assert_eq!(linked(&shell, cx), [remote("host-d")]);

    let _e = WorkspaceHost::offer(&client, "host-e", cx);
    pair_with(
        &shell,
        &client,
        tcode_client::pairing::PairedHost {
            space_id: Some("space".into()),
            space_name: Some("Shared".into()),
            ..saved_machine("host-e", false)
        },
        cx,
    );
    assert_eq!(linked(&shell, cx), [remote("host-e")]);
}

#[gpui::test]
fn group_roster_updates_stay_out_of_standalone_views_and_open_in_their_group(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    let (shell, hosts, client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false)],
        Default::default(),
        1200.,
    );
    let key_solo = remote("solo");
    let solo = store_on(&shell, "solo", cx);
    hosts[&key_solo].come_up(&solo, Vec::new(), None, cx);

    let _b = WorkspaceHost::offer(&client, "host-b", cx);
    client.remember_host(saved_machine("host-b", true)).unwrap();
    draw(cx);
    assert_eq!(linked(&shell, cx), std::slice::from_ref(&key_solo));
    assert_eq!(store_of(&shell, cx), solo);

    cx.update(|w, cx| shell.update(cx, |s, cx| s.open_group("group".into(), None, w, cx)));
    draw(cx);
    assert_eq!(linked(&shell, cx), [remote("host-b")]);
    let b = store_on(&shell, "host-b", cx);

    let _c = WorkspaceHost::offer(&client, "host-c", cx);
    client.remember_host(saved_machine("host-c", true)).unwrap();
    let _other = WorkspaceHost::offer(&client, "other-solo", cx);
    client
        .remember_host(saved_machine("other-solo", false))
        .unwrap();
    draw(cx);
    assert_eq!(linked(&shell, cx), [remote("host-b"), remote("host-c")]);
    assert_eq!(store_on(&shell, "host-b", cx), b, "B's link is kept");
}

#[gpui::test]
fn a_launch_outside_the_kept_view_leaves_that_view_behind(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, _hosts, client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false), saved_machine("host-b", true)],
        tcode_client::host::ClientPreferences {
            navigation: Some(
                serde_json::json!({ "history": ["threads", "thread"], "thread": { "host": "solo", "session_id": "thread-1" }, "panel": "diff" }),
            ),
            workspace: Some(tcode_client::host::WorkspacePreference {
                scope: Some(tcode_client::host::WorkspaceScope::Group {
                    group_id: "group".into(),
                }),
                ..Default::default()
            }),
            ..Default::default()
        },
        1200.,
    );
    let key_solo = remote("solo");
    assert_eq!(linked(&shell, cx), std::slice::from_ref(&key_solo));
    let _c = WorkspaceHost::offer(&client, "host-c", cx);
    client.remember_host(saved_machine("host-c", true)).unwrap();
    draw(cx);
    assert_eq!(linked(&shell, cx), [key_solo]);
}

#[gpui::test]
fn a_launch_that_names_no_host_reopens_the_kept_view(cx: &mut TestAppContext) {
    use tcode_client::host::WorkspaceScope;
    let _g = locale();
    let kept = WorkspaceScope::Host {
        host_id: "studio".into(),
    };
    for (saved, opens, keeps) in [
        (
            vec![saved_machine("studio", false)],
            remote("studio"),
            kept.clone(),
        ),
        (Vec::new(), HostKey::Local, WorkspaceScope::Local),
    ] {
        let client = Rc::new(
            TestHost::named("tablet", "tablet")
                .with_hosts(saved.clone())
                .with_preferences(tcode_client::host::ClientPreferences {
                    workspace: Some(tcode_client::host::WorkspacePreference {
                        scope: Some(kept.clone()),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
        );
        let _machines: Vec<_> = saved
            .iter()
            .map(|h| WorkspaceHost::offer(&client, &h.host_id, cx))
            .collect();
        let desktop: Rc<dyn ClientHost> = client.clone();
        let (shell, _local, cx) = mount_with(cx, Some(desktop));
        assert_eq!(linked(&shell, cx), [opens]);
        assert_eq!(
            client
                .load_preferences()
                .unwrap()
                .workspace
                .and_then(|w| w.scope),
            Some(keeps)
        );
    }
}

#[gpui::test]
fn machines_page_opens_the_clicked_group_member_or_standalone_machine(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, client, cx) = mount_workspace(
        cx,
        vec![
            saved_machine("solo", false),
            saved_machine("nas", true),
            saved_machine("desk", true),
        ],
        Default::default(),
        393.,
    );
    let key_solo = remote("solo");
    let solo = store_on(&shell, "solo", cx);
    hosts[&key_solo].come_up(&solo, Vec::new(), None, cx);
    assert_eq!(linked(&shell, cx), std::slice::from_ref(&key_solo));

    let open_hosts = |cx: &mut VisualTestContext| {
        ws_upd(&shell, cx, |s, cx| s.go(Destination::Hosts, cx));
        settle(cx);
    };

    open_hosts(cx);
    click("host-group-group", cx);
    settle(cx);
    assert_eq!(linked(&shell, cx), [remote("nas"), remote("desk")]);
    let nas_store = store_on(&shell, "nas", cx);

    open_hosts(cx);
    click("host-nas", cx);
    settle(cx);
    assert_eq!(linked(&shell, cx), [remote("nas")]);
    assert_eq!(
        store_on(&shell, "nas", cx),
        nas_store,
        "reuses the already open link"
    );

    let _solo_again = WorkspaceHost::offer(&client, "solo", cx);
    open_hosts(cx);
    click("host-solo", cx);
    settle(cx);
    assert_eq!(linked(&shell, cx), [key_solo]);
}

#[gpui::test]
fn an_unmentionable_thread_still_splits_the_pane_over_the_card(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (a, b) = two_host_keys();
    let card = bounds("composer-card", cx);
    let edge = gpui::point(card.right() - px(2.), card.center().y);
    drag_row("sidebar-thread-host-b/thread-2", edge, cx);
    assert!(bound("pane-drop-indicator", cx));
    cx.simulate_mouse_up(edge, MouseButton::Left, Default::default());
    draw(cx);
    serve_thread(&hosts[&b].host, "thread-2");
    settle(cx);
    assert_eq!(pane_hosts(&shell, cx), [a, b]);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-2".into())]
    );
    assert!(!bound("composer-mention", cx));
}

#[gpui::test]
fn another_machines_thread_is_mentioned_with_its_machine(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (a, _) = two_host_keys();
    serve_mention_composer(&hosts[&a].host, "thread-1", false);
    settle(cx);
    let pane = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx)[0].clone());
    type_into(&pane, cx);
    cx.simulate_input("@thread-2");
    settle(cx);
    click("menu-row-1", cx);
    settle(cx);
    let card = bounds("composer-card", cx);
    let into = gpui::point(card.left() + px(16.), card.top() + px(24.));
    drag_row("sidebar-thread-host-b/thread-2", into, cx);
    assert!(!bound("pane-drop-indicator", cx));
    cx.simulate_mouse_up(into, MouseButton::Left, Default::default());
    settle(cx);
    assert!(bound("composer-mention", cx));
    click("send-message", cx);
    assert_eq!(
        turns_sent(&hosts[&a].host),
        [(
            "thread-1".into(),
            "[@thread-2](tcode-thread://thread-2@host-b) [@thread-2](tcode-thread://thread-2@host-b)"
                .into()
        )]
    );
}

#[gpui::test]
fn a_long_mention_of_another_machines_thread_keeps_its_machine_inside_a_narrow_composer(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (a, b) = two_host_keys();
    let mut long = codex_meta(PANES_CWD, "thread-2", 1);
    long.title =
        "thread-2 start a Haiku subagent that reads the repository layout and reports back".into();
    hosts[&b].host.send([ev_index(vec![long], Vec::new())]);
    serve_mention_composer(&hosts[&a].host, "thread-1", false);
    settle(cx);
    let pane = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx)[0].clone());
    type_into(&pane, cx);
    cx.simulate_input("@thread-2");
    settle(cx);
    click("menu-row-1", cx);
    settle(cx);
    cx.simulate_resize(gpui::size(px(330.), px(852.)));
    settle(cx);
    let card = bounds("composer-card", cx);
    let machine = bounds("mention-machine", cx);
    assert!(
        machine.right() <= card.right(),
        "the machine ({machine:?}) stays inside the composer ({card:?})"
    );
}

#[gpui::test]
fn every_mention_row_keeps_its_title_inside_a_narrow_menu(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (a, b) = two_host_keys();
    let long = |id: &str| {
        let mut meta = codex_meta(PANES_CWD, id, 1);
        meta.title =
            format!("{id} subagent result reporting via the repository layout and mention menu");
        meta
    };
    hosts[&a].host.send([ev_index(
        vec![codex_meta(PANES_CWD, "thread-1", 2), long("thread-3")],
        Vec::new(),
    )]);
    hosts[&b]
        .host
        .send([ev_index(vec![long("thread-2")], Vec::new())]);
    serve_mention_composer(&hosts[&a].host, "thread-1", false);
    settle(cx);
    let pane = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx)[0].clone());
    type_into(&pane, cx);
    cx.simulate_input("@thread-");
    settle(cx);
    cx.simulate_resize(gpui::size(px(330.), px(852.)));
    settle(cx);
    let rows: Vec<_> = (0..8)
        .filter_map(|index| {
            let row = cx.debug_bounds(Box::leak(format!("menu-row-{index}").into_boxed_str()))?;
            let title = cx.debug_bounds(Box::leak(
                format!("menu-row-{index}-title").into_boxed_str(),
            ))?;
            Some((index, row, title))
        })
        .collect();
    assert!(rows.len() >= 2, "both threads are offered: {rows:?}");
    for (index, row, title) in rows {
        assert!(
            title.right() <= row.right(),
            "row {index}'s title ({title:?}) stays inside its row ({row:?})"
        );
    }
}

#[gpui::test]
fn a_bare_link_beside_belongs_to_its_conversations_machine_and_is_copied_with_it(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (a, b) = two_stores(&shell, cx);
    let (key_a, key_b) = two_host_keys();
    let mut second = codex_meta(PANES_CWD, "thread-2", 1);
    second.title = "Second on B".into();
    hosts[&key_b].host.send([ev_index(
        vec![codex_meta(PANES_CWD, "thread-1", 2), second],
        Vec::new(),
    )]);
    let target = b.read_with(cx, |s, _| s.thread_key("thread-1"));
    cx.update(|window, cx| window.dispatch_action(Box::new(OpenInNewPane(target)), cx));
    serve_mention_composer(&hosts[&key_a].host, "thread-1", false);
    serve_status(&hosts[&key_b].host, "thread-1", false);
    hosts[&key_b].host.send([ev_snap(
        "thread-1",
        1,
        vec![
            turn_start("turn-1"),
            msg_done("said", "See [@thread-2](tcode-thread://thread-2)."),
            turn_done("turn-1"),
        ],
    )]);
    cx.run_until_parked();
    settle(cx);
    assert_eq!(pane_hosts(&shell, cx), [key_a.clone(), key_b.clone()]);

    let panes = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx));
    type_into(&panes[0], cx);
    assert_eq!(store_of(&shell, cx), a, "A's pane is the current one");
    let chip = bounds("markdown-mention", cx);
    assert!(
        panes[1]
            .read_with(cx, |pane, _| pane.bounds())
            .contains(&chip.center())
    );
    cx.simulate_mouse_down(chip.center(), MouseButton::Right, Default::default());
    cx.simulate_mouse_up(chip.center(), MouseButton::Right, Default::default());
    settle(cx);
    let last = (0..8)
        .filter(|index| {
            cx.debug_bounds(format!("menu-item-{index}").leak())
                .is_some()
        })
        .last()
        .expect("the chip's menu");
    click(format!("menu-item-{last}").leak(), cx);
    settle(cx);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("tcode-thread://thread-2@host-b".into())
    );

    type_into(&panes[0], cx);
    keys(
        if cfg!(target_os = "macos") {
            "cmd-v"
        } else {
            "ctrl-v"
        },
        cx,
    );
    settle(cx);
    let _ = sent(&hosts[&key_a].host);
    keys("enter", cx);
    assert_eq!(
        turns_sent(&hosts[&key_a].host),
        [("thread-1".into(), "tcode-thread://thread-2@host-b".into())]
    );

    type_into(&panes[0], cx);
    click("markdown-mention", cx);
    serve_thread(&hosts[&key_b].host, "thread-2");
    cx.run_until_parked();
    settle(cx);
    assert!(b.read_with(cx, |s, _| s.is_thread_open("thread-2")));
    assert!(!a.read_with(cx, |s, _| s.is_thread_open("thread-2")));
}

#[gpui::test]
fn a_thread_of_another_host_opens_beside_and_each_pane_sends_to_its_own(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (a, b) = two_stores(&shell, cx);
    let (key_a, key_b) = two_host_keys();
    assert_eq!(named_hosts(&shell, cx), [None], "one host, no name");
    open_pane_on(&shell, &hosts, &b, &key_b, "thread-1", cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-1".into())]
    );
    assert_eq!(pane_hosts(&shell, cx), [key_a.clone(), key_b.clone()]);
    assert_eq!(store_of(&shell, cx), b, "B's pane is the current one");
    let named = named_hosts(&shell, cx);
    assert!(
        named.iter().all(Option::is_some) && named[0] != named[1],
        "each header names its own host: {named:?}"
    );
    for store in [&a, &b] {
        assert!(store.read_with(cx, |s, _| s.is_thread_open("thread-1")));
        assert!(!store.read_with(cx, |s, _| s.is_thread_open("thread-2")));
    }
    let _ = sent(&hosts[&key_a].host);
    let _ = sent(&hosts[&key_b].host);

    send_to_panes(&shell, &["to a", "to b"], cx);
    assert_eq!(
        turns_sent(&hosts[&key_a].host),
        [("thread-1".to_owned(), "to a".to_owned())]
    );
    assert_eq!(
        turns_sent(&hosts[&key_b].host),
        [("thread-1".to_owned(), "to b".to_owned())]
    );
}

#[gpui::test]
fn a_relaunch_returns_to_the_current_panes_host(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (key_a, key_b) = two_host_keys();
    let returns_to = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            crate::last_host_target(
                cx.global::<crate::remote::ClientAttachment>()
                    .host()
                    .as_ref(),
            )
            .map(|t| t.key())
        })
    };
    assert_eq!(returns_to(cx), Some(key_a.clone()));

    let b = store_on(&shell, "host-b", cx);
    open_pane_on(&shell, &hosts, &b, &key_b, "thread-1", cx);
    assert_eq!(pane_hosts(&shell, cx), [key_a.clone(), key_b.clone()]);
    assert_eq!(returns_to(cx), Some(key_b.clone()), "the pane beside");

    let panes = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx));
    type_into(&panes[0], cx);
    assert_eq!(store_of(&shell, cx), store_on(&shell, "host-a", cx));
    assert_eq!(returns_to(cx), Some(key_a.clone()), "the pane entered");

    b.update(cx, |s, cx| s.show_thread("thread-2".into(), cx));
    serve_and_load(&shell, &hosts[&key_b].host, "thread-2", cx);
    assert_eq!(pane_hosts(&shell, cx), [key_b.clone(), key_b.clone()]);
    assert_eq!(returns_to(cx), Some(key_b), "the thread the pane shows");
}

#[gpui::test]
fn a_view_only_machines_thread_takes_no_message(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, _client, cx) = mount_workspace(cx, two_hosts(), Default::default(), 1600.);
    cx.update(|_, cx| crate::shortcut::init(cx));
    let (key_a, key_b) = two_host_keys();
    let (a, b) = two_stores(&shell, cx);
    hosts[&key_a].come_up_as(&a, Vec::new(), None, true, cx);
    hosts[&key_b].come_up(&b, Vec::new(), None, cx);
    for key in [&key_a, &key_b] {
        hosts[key].host.send([panes_index(&[])]);
    }
    a.update(cx, |s, cx| s.show_thread("thread-1".into(), cx));
    serve_and_load(&shell, &hosts[&key_a].host, "thread-1", cx);
    open_pane_on(&shell, &hosts, &b, &key_b, "thread-1", cx);
    assert_eq!(pane_hosts(&shell, cx), [key_a.clone(), key_b.clone()]);

    let panes = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx));
    type_into(&panes[0], cx);
    assert_eq!(
        typed_reaches(&hosts[&key_a].host, cx),
        Vec::<String>::new(),
        "the machine that lets this device only view it is sent nothing"
    );
    type_into(&panes[1], cx);
    assert_eq!(typed_reaches(&hosts[&key_b].host, cx), ["thread-1"]);
}

#[gpui::test]
fn the_palette_lists_each_hosts_threads_under_its_name_and_acts_on_that_host(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let a = store_on(&shell, "host-a", cx);
    let (key_a, key_b) = two_host_keys();
    threads_in_a_project(&hosts, cx);
    search_palette(&shell, "thread-2", cx);
    for caption in ["Threads on host-a", "Threads on host-b"] {
        assert!(
            cx.debug_bounds(format!("palette-caption-{caption}").leak())
                .is_some(),
            "{caption}"
        );
    }
    assert!(!bound("palette-caption-Threads", cx));
    click("palette-row-1", cx);
    serve_and_load(&shell, &hosts[&key_b].host, "thread-2", cx);
    assert_eq!(pane_hosts(&shell, cx), std::slice::from_ref(&key_b));
    assert_eq!(pane_threads(&shell, cx), [Some("thread-2".into())]);
    assert!(!a.read_with(cx, |s, _| s.is_thread_open("thread-2")));

    heard(&hosts[&key_a], cx);
    heard(&hosts[&key_b], cx);
    search_palette(&shell, "quick", cx);
    click("palette-row-1", cx);
    assert_eq!(drafts_asked(&hosts[&key_b]), [None]);
    assert_eq!(drafts_asked(&hosts[&key_a]), []);

    reject_auth(&hosts, &key_b, cx);
    search_palette(&shell, "thread-2", cx);
    assert!(bound("palette-caption-Threads on host-a", cx));
    assert!(!bound("palette-caption-Threads on host-b", cx));
    ws_upd(&shell, cx, |s, cx| s.close_palette(cx));
    settle(cx);
    search_palette(&shell, "quick", cx);
    assert!(!bound("palette-row-1", cx), "A's alone");
    click("palette-row-0", cx);
    assert_eq!(drafts_asked(&hosts[&key_a]), [None]);
    assert_eq!(drafts_asked(&hosts[&key_b]), []);
}

#[gpui::test]
fn a_message_search_asks_every_host_and_opens_a_hit_on_its_own(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let key_b = remote("host-b");
    search_palette(&shell, "zebra", cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    draw(cx);
    for (host, session) in [("host-a", "thread-1"), ("host-b", "thread-2")] {
        let host = &hosts[&remote(host)].host;
        let [id] = search_queries(host, "zebra")[..] else {
            panic!("one search asked of each host")
        };
        answer_query(host, id, search_hits(session, 1));
    }
    settle(cx);
    for caption in ["Messages on host-a", "Messages on host-b"] {
        assert!(
            cx.debug_bounds(format!("palette-caption-{caption}").leak())
                .is_some(),
            "{caption}"
        );
    }
    click("palette-row-1", cx);
    serve_and_load(&shell, &hosts[&key_b].host, "thread-2", cx);
    assert_eq!(pane_hosts(&shell, cx), [key_b]);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-2".into())]);
}

#[gpui::test]
fn a_search_answer_for_an_earlier_query_is_not_listed(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let host = &hosts[&remote("host-a")].host;
    search_palette(&shell, "zebra", cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    draw(cx);
    let [earlier] = search_queries(host, "zebra")[..] else {
        panic!("the first query is asked")
    };
    cx.simulate_input("s");
    cx.executor().advance_clock(Duration::from_millis(200));
    draw(cx);
    let [later] = search_queries(host, "zebras")[..] else {
        panic!("the second query is asked")
    };
    answer_query(host, later, search_hits("thread-1", 1));
    answer_query(host, earlier, search_hits("thread-1", 2));
    settle(cx);
    assert!(bound("palette-caption-Messages on host-a", cx));
    assert!(bound("palette-row-0", cx));
    assert!(
        !bound("palette-row-1", cx),
        "the earlier query's two hits are not listed"
    );
}

#[gpui::test]
fn a_hosts_toast_names_it_and_its_operations_stay_its_own(cx: &mut TestAppContext) {
    use tcode_protocol::{
        ProviderUpdateAvailable, ProviderUpdateRun, RuntimeOperationId, RuntimeToast,
    };
    let _g = locale();
    let (_shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let (key_a, key_b) = two_host_keys();
    let says = |cx: &mut VisualTestContext, text: &str| {
        cx.debug_bounds(format!("toast-says-{text}").leak())
            .is_some()
    };
    send_toast(
        &hosts[&key_b].host,
        RuntimeToast::ProviderUpdatesAvailable {
            updates: vec![ProviderUpdateAvailable {
                provider: agent::ProviderKind::Codex,
                version: "2.0.0".into(),
                automatic: true,
            }],
        },
        cx,
    );
    assert!(says(cx, "host-b: Update available: Codex v2.0.0"));
    let _ = sent(&hosts[&key_a].host);
    let _ = sent(&hosts[&key_b].host);
    click("toast-action", cx);
    let updates = |host: &HostKey| {
        sent(&hosts[host].host)
            .into_iter()
            .filter(|p| matches!(p, ClientPayload::Command(Command::UpdateProviders { .. })))
            .count()
    };
    assert_eq!((updates(&key_a), updates(&key_b)), (0, 1));

    let run = |completed| ProviderUpdateRun {
        total: 1,
        completed,
        current: Some(agent::ProviderKind::Codex),
        failed: Vec::new(),
    };
    for host in [&key_a, &key_b] {
        send_toast(
            &hosts[host].host,
            RuntimeToast::ProviderUpdateStarted {
                operation: RuntimeOperationId(1),
                run: run(0),
            },
            cx,
        );
    }
    send_toast(
        &hosts[&key_a].host,
        RuntimeToast::ProviderUpdateFinished {
            operation: RuntimeOperationId(1),
            run: run(1),
        },
        cx,
    );
    assert!(
        says(cx, "host-b: Updating Codex… 0/1") && !says(cx, "host-a: Updating Codex… 0/1"),
        "A's update finished and B's goes on"
    );
    send_toast(
        &hosts[&key_a].host,
        RuntimeToast::ProviderUpdateProgress {
            operation: RuntimeOperationId(2),
            run: run(0),
        },
        cx,
    );
    assert!(
        says(cx, "host-a: Updating Codex… 0/1"),
        "A's second update shows from its progress"
    );
}

#[gpui::test]
fn a_hosts_tcode_update_toast_opens_its_about_page_and_stays_away_while_that_shows(
    cx: &mut TestAppContext,
) {
    use tcode_protocol::{RuntimeNotice, RuntimeNotification};
    let _g = locale();
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let (key_a, key_b) = two_host_keys();
    let says = |host: &HostKey, version: &str, cx: &mut VisualTestContext| {
        hosts[host].host.send1(
            Topic::RuntimeEvents,
            ServerEvent::Runtime(RuntimeNotification::Notice(
                RuntimeNotice::TcodeUpdateAvailable {
                    version: version.into(),
                },
            )),
        );
        settle(cx);
        cx.debug_bounds(
            format!(
                "toast-says-{}: Tcode {version} available",
                if host == &key_a { "host-a" } else { "host-b" }
            )
            .leak(),
        )
        .is_some()
    };
    assert!(says(&key_b, "9.0.0", cx));
    click("toast-action", cx);
    settle(cx);
    assert_eq!(dest(&shell, cx), Destination::Settings);
    assert!(bound("tcode-check-machine", cx));
    assert!(!says(&key_b, "9.0.1", cx), "B's About page is on screen");
    assert!(says(&key_a, "9.0.2", cx), "A's is not");
}

#[cfg(unix)]
#[gpui::test]
fn stopping_a_plugin_change_from_its_toast_ends_the_command_it_started(cx: &mut TestAppContext) {
    use std::io::Read as _;
    use tcode_core::settings::ProfileSettingsPatch;
    let _g = locale();
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    reduce_motion(cx);
    let root = crate::store::tests::scratch_root("plugin-change-stop");
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("install"), "exec 3>\"$1\"\nexec sleep 86400\n").unwrap();
    let source = root.join("source");
    assert!(
        tcode_services::process::command("mkfifo")
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    let disk = tcode_services::store::SessionStore::open_at(root.join("data")).unwrap();
    let (_shell, store, host, mut driver, cx) = mount_on_host(cx, disk, None);
    for patch in [
        ProfileSettingsPatch::SetBinaryPath(Some("/bin/sh".into())),
        ProfileSettingsPatch::SetHomePath(Some(home.clone())),
    ] {
        driver.command(
            cx,
            Command::UpdateProfileSettings {
                profile_id: "pi".into(),
                patch,
            },
        );
    }
    driver.command(
        cx,
        Command::RefreshProviderPlugins {
            profile_id: "pi".into(),
            cwd: None,
        },
    );
    driver.wait_until(cx, "pi's listing", |cx| {
        store.read_with(cx, |s, _| {
            s.provider_plugin_catalog("pi", None)
                .is_some_and(|c| !c.loading)
        })
    });
    driver.command(
        cx,
        Command::InstallProviderPlugin {
            profile_id: "pi".into(),
            entry_id: source.to_string_lossy().into_owned(),
            scope: agent::PluginScope::User,
            cwd: None,
        },
    );
    let mut held = std::fs::File::open(&source).unwrap();
    driver.settle_until(cx, "the change's toast", |cx| bound("toast-action", cx));
    click("toast-action", cx);
    let mut rest = Vec::new();
    held.read_to_end(&mut rest).unwrap();
    assert!(rest.is_empty());
    driver.shutdown(cx, &host);
    let _ = std::fs::remove_dir_all(root);
}

#[gpui::test]
fn a_failed_git_actions_toast_gives_its_detail_and_retries_the_same_action(
    cx: &mut TestAppContext,
) {
    use tcode_protocol::{GitActionRequest, RuntimeOperationId, RuntimeToast};
    let _g = locale();
    let (_shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let host = &hosts[&remote("host-a")].host;
    let detail = "fatal: the remote end hung up unexpectedly\n  (see `git help push`)";
    let failed = GitActionRequest {
        session_id: "thread-1".into(),
        action: tcode_core::git::GitAction::CommitPush,
        message: Some("Ship the parser".into()),
        included: Some(vec!["src/parse.rs".into()]),
        feature_branch: Some("parser".into()),
    };
    send_toast(
        host,
        RuntimeToast::GitFailed {
            operation: RuntimeOperationId(1),
            detail: detail.into(),
            retry: failed.clone(),
        },
        cx,
    );
    click("toast-copy", cx);
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()),
        Some(detail.to_owned())
    );
    let _ = sent(host);
    click("toast-action", cx);
    let retried: Vec<_> = sent(host)
        .into_iter()
        .filter_map(|p| match p {
            ClientPayload::Command(Command::RunGitAction {
                session_id,
                action,
                message,
                included,
                feature_branch,
            }) => Some(GitActionRequest {
                session_id,
                action,
                message,
                included,
                feature_branch,
            }),
            _ => None,
        })
        .collect();
    assert_eq!(retried, [failed]);
}

#[gpui::test]
fn settings_set_the_host_chosen_and_this_devices_rows_whichever_it_is(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, client, cx) = mount_workspace(cx, two_hosts(), Default::default(), 1200.);
    cx.update(|_, cx| crate::shortcut::init(cx));
    let (a, b) = two_stores(&shell, cx);
    let (key_a, key_b) = two_host_keys();
    for (key, store) in [(&key_a, &a), (&key_b, &b)] {
        hosts[key].come_up(store, Vec::new(), None, cx);
        hosts[key].host.send([panes_index(&[])]);
    }
    b.update(cx, |s, cx| s.show_thread("thread-1".into(), cx));
    serve_and_load(&shell, &hosts[&key_b].host, "thread-1", cx);
    assert_eq!(pane_hosts(&shell, cx), std::slice::from_ref(&key_b));
    heard(&hosts[&key_a], cx);
    heard(&hosts[&key_b], cx);
    let patches = |host: &WorkspaceHost| {
        sent(&host.host)
            .into_iter()
            .filter(|p| matches!(p, ClientPayload::Command(Command::PatchSettings { .. })))
            .count()
    };

    ws_upd(&shell, cx, |s, cx| s.open_settings(cx));
    settle(cx);
    assert!(!bound("settings-machine-caption", cx));
    click("settings-nav-threads", cx);
    click("delete-confirm", cx);
    assert_eq!((patches(&hosts[&key_a]), patches(&hosts[&key_b])), (0, 1));

    click("settings-host-selector", cx);
    for host in ["settings-host-host-a", "settings-host-host-b"] {
        assert!(bound(host, cx), "{host}");
    }
    click("settings-host-host-a", cx);
    settle(cx);
    click("delete-confirm", cx);
    assert_eq!((patches(&hosts[&key_a]), patches(&hosts[&key_b])), (1, 0));

    let device_name = || client.preferences.borrow().device_name.clone();
    click("settings-nav-general", cx);
    click("device-name-field", cx);
    cx.simulate_input(" desk");
    assert_eq!(device_name().as_deref(), Some("tablet desk"));
    click("settings-host-selector", cx);
    click("settings-host-host-b", cx);
    settle(cx);
    click("device-name-field", cx);
    cx.simulate_input("!");
    assert_eq!(device_name().as_deref(), Some("tablet desk!"));
    assert_eq!((patches(&hosts[&key_a]), patches(&hosts[&key_b])), (0, 0));

    resize(cx, 393.);
    settle(cx);
    click("settings-host-selector", cx);
    click("settings-host-host-a", cx);
    click("settings-nav-threads", cx);
    settle(cx);
    click("delete-confirm", cx);
    assert_eq!((patches(&hosts[&key_a]), patches(&hosts[&key_b])), (1, 0));

    reject_auth(&hosts, &key_b, cx);
    resize(cx, 1200.);
    settle(cx);
    assert!(!bound("settings-host-selector", cx));
    assert!(bound("settings-machine-caption", cx));
}

#[gpui::test]
fn a_new_thread_with_none_current_starts_on_the_host_picked(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, hosts, _client, cx) = mount_workspace(cx, two_hosts(), Default::default(), 393.);
    reduce_motion(cx);
    let (key_a, key_b) = two_host_keys();
    let (a, b) = two_stores(&shell, cx);
    for (key, store, at) in [(&key_a, &a, 100), (&key_b, &b, 200)] {
        let project = panes_project("shared");
        hosts[key].come_up(store, vec![project.clone()], None, cx);
        let mut meta = codex_meta(PANES_CWD, "thread", at);
        meta.project_id = Some(project.id.clone());
        hosts[key].host.send([ev_index(vec![meta], vec![project])]);
    }
    settle(cx);
    assert_eq!(store_of(&shell, cx), a);
    assert_eq!(shell.read_with(cx, |s, cx| s.page_thread(cx)), None);
    heard(&hosts[&key_a], cx);
    heard(&hosts[&key_b], cx);

    click("compact-new-thread", cx);
    settle(cx);
    let recent = bounds("picker-project-host-b/shared", cx);
    assert!(recent.top() < bounds("picker-project-host-a/shared", cx).top());
    for host in hosts.values() {
        assert!(drafts_asked(host).is_empty(), "wait for the user's choice");
    }

    tap(recent.center(), cx);
    assert_eq!(drafts_asked(&hosts[&key_a]), Vec::<Option<String>>::new());
    ack_draft_matching(
        &hosts[&key_b].host,
        "draft",
        |p| matches!(p, ClientPayload::Command(Command::StartDraft { project_id, .. }) if project_id == "shared"),
    );
    cx.run_until_parked();
    settle(cx);
    assert_eq!(store_of(&shell, cx), b, "the column goes to B");
    assert_eq!(pane_threads(&shell, cx), [Some("draft".into())]);
}

#[gpui::test]
fn the_flat_plus_starts_in_the_most_recent_writable_project(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, hosts, _, cx) = mount_workspace(cx, two_hosts(), Default::default(), 1200.);
    let (key_a, key_b) = two_host_keys();
    let (a, b) = two_stores(&shell, cx);
    hosts[&key_a].come_up_as(&a, vec![panes_project("read-only")], None, true, cx);
    let projects = vec![panes_project("first"), panes_project("recent")];
    hosts[&key_b].come_up(&b, projects.clone(), None, cx);
    let thread = |project: &str, at| {
        let mut meta = codex_meta(PANES_CWD, project, at);
        meta.project_id = Some(project.into());
        meta
    };
    hosts[&key_a].host.send([ev_index(
        vec![thread("read-only", 300)],
        vec![panes_project("read-only")],
    )]);
    hosts[&key_b].host.send([(
        Topic::Index,
        ServerEvent::IndexSnapshot(IndexSnapshot {
            summary: tcode_protocol::IndexSummary {
                outside_updated_at: [("recent".into(), 200)].into(),
                ..Default::default()
            },
            sessions: vec![thread("first", 100)],
            projects,
        }),
    )]);
    settle(cx);
    heard(&hosts[&key_a], cx);
    heard(&hosts[&key_b], cx);
    click("new-flat-thread", cx);
    assert!(drafts_asked(&hosts[&key_a]).is_empty());
    assert_eq!(drafts_asked(&hosts[&key_b]), [Some("recent".to_owned())]);
}

#[gpui::test]
fn repairing_rebuilds_a_link_the_machine_rejected(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, client, cx) = mount_restored(cx, &["threads"], true);
    let rejected = tcode_client::ConnectionState::Offline {
        reason: tcode_client::ConnectionFailure::AuthenticationRejected,
    };
    host.states.send_blocking(rejected.clone()).unwrap();
    cx.run_until_parked();
    assert_eq!(
        store_of(&shell, cx).read_with(cx, |s, _| s.connection_state()),
        rejected
    );
    let saved = client.hosts.borrow()[0].clone();
    client
        .fallback_transports
        .borrow_mut()
        .push(transport_pair().0);
    let open = |host, cx: &mut VisualTestContext| {
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                s.open_host(AttachmentTarget::Remote(Box::new(host)), w, cx)
            })
        });
        cx.run_until_parked();
    };
    open(saved.clone(), cx);
    assert!(
        client.fallback_transports.borrow().is_empty(),
        "the refused link is replaced"
    );
    assert_ne!(
        store_of(&shell, cx).read_with(cx, |s, _| s.connection_state()),
        rejected
    );

    open(saved.clone(), cx);
    client
        .fallback_transports
        .borrow_mut()
        .push(transport_pair().0);
    let member = tcode_client::pairing::PairedHost {
        space_id: Some("space-1".into()),
        space_name: Some("Shared".into()),
        ..saved
    };
    open(member, cx);
    assert!(
        client.fallback_transports.borrow().is_empty(),
        "a space membership replaces the full link"
    );
}

#[gpui::test]
fn connecting_from_the_hosts_panel_releases_its_entity_before_attachment(cx: &mut TestAppContext) {
    let _g = locale();
    let studio = saved_machine("studio", false);
    let (shell, _hosts, _client, cx) = mount_workspace(
        cx,
        vec![studio.clone()],
        tcode_client::host::ClientPreferences {
            workspace: Some(Default::default()),
            ..Default::default()
        },
        393.,
    );
    ws_upd(&shell, cx, |s, cx| {
        s.go(Destination::Thread, cx);
        s.go(Destination::Panel, cx);
    });
    let hosts = shell.read_with(cx, |s, _| s.hosts.clone());
    cx.update(|w, cx| {
        hosts.update(cx, |_, cx| {
            request_host(
                HostRequest::Open(AttachmentTarget::Remote(Box::new(studio))),
                w,
                cx,
            )
        })
    });
    draw(cx);
    shell.read_with(cx, |s, cx| {
        assert!(s.store(cx).is_some());
        assert_eq!(s.window_state.read(cx).history(), [Destination::Threads]);
    });
    assert!(!cx.update(|w, cx| shell.update(cx, |s, cx| s.back(w, cx))));
}

#[gpui::test]
fn a_local_host_that_does_not_start_is_shown_and_retried(cx: &mut TestAppContext) {
    let _g = locale();
    cx.update(crate::test_client::init);
    let busy = "another Tcode host is already using the data directory /tmp/demo";
    let (local_transport, _, local_incoming, _) = transport_pair();
    let answers = RefCell::new(vec![Ok(local_transport), Err(busy.to_owned())]);
    let attempts = Rc::new(Cell::new(0));
    let local: LocalTransport = {
        let attempts = attempts.clone();
        Rc::new(move |_| {
            attempts.set(attempts.get() + 1);
            answers.borrow_mut().pop().expect("an unexpected start")
        })
    };
    let mut saved = paired_host("studio", "Studio");
    saved.addrs = vec!["127.0.0.1:47503".into()];
    let (remote_transport, _, _remote_incoming, _) = transport_pair();
    let mut desk_host = TestHost::named("desk", "desk")
        .with_hosts(vec![saved.clone()])
        .with_transports(vec![remote_transport]);
    desk_host.pair_error = Some("nothing is paired here");
    let desk: Rc<dyn ClientHost> = Rc::new(desk_host);
    cx.update(|cx| {
        cx.set_global(crate::remote::ClientAttachment::new(
            desk.clone(),
            true,
            request_host,
        ))
    });
    let (shell, cx) = open_shell_window(None, cx, move |window, cx| {
        let window_state = cx.new(|_| WindowState::default());
        AppShell::new(
            window_state,
            ShellSetup {
                local: Some(local),
                local_failure: Some(busy.to_owned()),
                initial: Some(AttachmentTarget::Remote(Box::new(saved))),
                ..Default::default()
            },
            window,
            cx,
        )
    });
    cx.update(|w, cx| set_back_target(w.window_handle(), &shell, cx));
    resize(cx, 1024.);
    let attached = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, cx| {
            s.store(cx)
                .map(|st| st.read(cx).remote_host_id().map(str::to_owned))
        })
    };
    let open_machines = |cx: &mut VisualTestContext| {
        ws_upd(&shell, cx, |s, cx| s.go(Destination::Hosts, cx));
        draw(cx);
    };

    open_machines(cx);
    assert_eq!(attempts.get(), 0, "the launch's failure is not asked again");
    assert_eq!(attached(cx), Some(Some("studio".into())));
    assert!(bound("hosts-local-failure", cx));

    click("hosts-local-retry", cx);
    assert_eq!(attempts.get(), 1, "Retry starts the local host again");
    assert_eq!(
        attached(cx),
        Some(Some("studio".into())),
        "a failed start keeps the machine the window is on"
    );
    open_machines(cx);
    assert!(bound("hosts-local-failure", cx));

    click("hosts-local-retry", cx);
    assert_eq!(attempts.get(), 2);
    assert_eq!(
        attached(cx),
        Some(None),
        "retrying This machine switches to the local host once it starts"
    );
    let store = shell
        .read_with(cx, |s, _| s.local_store())
        .expect("the local host opens");
    crate::store::tests::seed_full_scope(&store, &local_incoming, Vec::new(), cx);
    open_machines(cx);
    settle(cx);
    assert!(!bound("hosts-local-failure", cx));
}

#[gpui::test]
fn a_moving_projects_thread_cannot_send_and_another_hosts_still_does(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    threads_in_a_project(&hosts, cx);
    let (a, b) = two_stores(&shell, cx);
    let (key_a, key_b) = two_host_keys();
    open_pane_on(&shell, &hosts, &b, &key_b, "thread-1", cx);
    let project_id = a
        .read_with(cx, |s, _| {
            s.thread_meta("thread-1").and_then(|m| m.project_id.clone())
        })
        .expect("thread-1 is in a project");
    hosts[&key_a].host.send([(
        Topic::ProjectMoves,
        ServerEvent::ProjectMovesReplaced(tcode_protocol::ProjectMovesState {
            moving: vec![tcode_protocol::ProjectMoveStatus {
                move_id: "move-1".into(),
                project_id,
                machine: "host-c".into(),
                phase: tcode_protocol::MovePhase::SendingCode,
                done: 1,
                total: 4,
                commit_unknown: false,
                paused: None,
            }],
            ended: Vec::new(),
        }),
    )]);
    draw(cx);
    let _ = sent(&hosts[&key_a].host);
    let _ = sent(&hosts[&key_b].host);

    send_to_panes(&shell, &["to a", "to b"], cx);
    assert_eq!(turns_sent(&hosts[&key_a].host), [], "A's project is moving");
    assert_eq!(
        turns_sent(&hosts[&key_b].host),
        [("thread-1".to_owned(), "to b".to_owned())]
    );
}

#[gpui::test]
fn a_bare_link_in_a_brief_beside_is_copied_with_its_conversations_machine(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (a, b) = two_stores(&shell, cx);
    let (key_a, key_b) = two_host_keys();
    hosts[&key_b].host.send([ev_index(
        vec![
            codex_meta(PANES_CWD, "thread-1", 2),
            codex_meta(PANES_CWD, "thread-2", 1),
        ],
        Vec::new(),
    )]);
    let target = b.read_with(cx, |s, _| s.thread_key("thread-1"));
    cx.update(|window, cx| window.dispatch_action(Box::new(OpenInNewPane(target)), cx));
    serve_mention_composer(&hosts[&key_a].host, "thread-1", false);
    serve_status(&hosts[&key_b].host, "thread-1", false);
    let call = agent::ItemContent::ToolCall {
        image_reads: Vec::new(),
        name: "mcp__tcode_control__start_thread".into(),
        input: serde_json::json!({
            "project_id": "project", "provider": "codex", "title": "reader",
            "message": "Read [@thread-2](tcode-thread://thread-2) first."
        }),
        output: Some(r#"{"thread_id":"reader","created":true,"title":"reader"}"#.into()),
        status: agent::ItemStatus::Completed,
        family: None,
        workflow: None,
    };
    hosts[&key_b].host.send([ev_snap(
        "thread-1",
        1,
        vec![
            turn_start("turn-1"),
            agent::AgentEvent::ItemCompleted(item("start-1", call)),
            turn_done("turn-1"),
        ],
    )]);
    cx.run_until_parked();
    settle(cx);
    let panes = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx));
    click("thread-brief-start-1", cx);
    settle(cx);
    type_into(&panes[0], cx);
    assert_eq!(store_of(&shell, cx), a, "A's pane is the current one");

    let chip = bounds("markdown-mention", cx);
    cx.simulate_mouse_down(chip.center(), MouseButton::Right, Default::default());
    cx.simulate_mouse_up(chip.center(), MouseButton::Right, Default::default());
    settle(cx);
    let last = (0..8)
        .filter(|index| {
            cx.debug_bounds(format!("menu-item-{index}").leak())
                .is_some()
        })
        .last()
        .expect("the chip's menu");
    click(format!("menu-item-{last}").leak(), cx);
    settle(cx);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("tcode-thread://thread-2@host-b".into())
    );
}

#[gpui::test]
fn a_draft_whose_project_moved_opens_a_draft_in_the_project_on_the_other_machine(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    reduce_motion(cx);
    let (_shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (key_a, key_b) = two_host_keys();
    let mut moved = tcode_core::project::Project::from_root(PANES_CWD.into());
    let old_id = moved.id.clone();
    moved.id = "moved-here".into();
    moved.former_ids = vec![old_id.clone()];
    hosts[&key_b].host.send([ev_index(Vec::new(), vec![moved])]);
    draw(cx);
    let mut status = session_status("thread-1", std::path::Path::new(PANES_CWD));
    status.draft = true;
    status.project_id = Some(old_id.clone());
    hosts[&key_a].host.send([
        ev_status(status),
        (
            Topic::ProjectMoves,
            ServerEvent::ProjectMovesReplaced(tcode_protocol::ProjectMovesState {
                moving: Vec::new(),
                ended: Vec::new(),
            }),
        ),
    ]);
    draw(cx);
    hosts[&key_a].host.send([(
        Topic::ProjectMoves,
        ServerEvent::ProjectMovesReplaced(tcode_protocol::ProjectMovesState {
            moving: Vec::new(),
            ended: vec![tcode_protocol::EndedProjectMove {
                move_id: "move-1".into(),
                project_id: old_id,
                project_name: "panes".into(),
                machine: "host-b".into(),
                thread_ids: Vec::new(),
                outcome: tcode_protocol::MoveOutcome::Moved,
            }],
        }),
    )]);
    draw(cx);
    hosts[&key_a].host.send([ev_index(
        vec![codex_meta(PANES_CWD, "thread-2", 1)],
        Vec::new(),
    )]);
    settle(cx);
    let _ = sent(&hosts[&key_b].host);

    click("moved-away-open", cx);
    settle(cx);
    assert!(
        sent(&hosts[&key_b].host).iter().any(|payload| matches!(
            payload,
            ClientPayload::Command(Command::StartDraft { project_id, .. }) if project_id == "moved-here"
        )),
        "opening the machine a draft's project moved to starts a draft in that project there"
    );
}

#[gpui::test]
fn a_thread_header_in_a_window_of_several_machines_names_its_machine(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (_shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    threads_in_a_project(&hosts, cx);
    settle(cx);
    assert!(
        cx.debug_bounds("chat-crumb").is_some(),
        "the thread's project is shown in its header"
    );
    assert!(
        cx.debug_bounds("chat-crumb-machine").is_some(),
        "the header names the machine the thread is on"
    );
}

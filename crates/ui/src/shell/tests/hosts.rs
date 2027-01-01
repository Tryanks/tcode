use super::*;
use tcode_client::host::WorkspaceScope;

fn two_host_keys() -> (HostKey, HostKey) {
    (
        HostKey::Remote("host-a".into()),
        HostKey::Remote("host-b".into()),
    )
}

fn two_stores(
    shell: &Model<AppShell>,
    cx: &Driver,
) -> (Model<WorkspaceStore>, Model<WorkspaceStore>) {
    (store_on(shell, "host-a", cx), store_on(shell, "host-b", cx))
}

fn panes_project(id: &str) -> tcode_core::project::Project {
    crate::store::tests::project_at(id, std::path::Path::new(PANES_CWD))
}

fn open_pane_on(
    shell: &Model<AppShell>,
    hosts: &std::collections::HashMap<HostKey, WorkspaceHost>,
    store: &Model<WorkspaceStore>,
    key: &HostKey,
    thread: &str,
    cx: &mut Driver,
) {
    let target = store.read_with(cx, |store, _| store.thread_key(thread));
    cx.update(|window, cx| window.dispatch_action(Box::new(OpenInNewPane(target)), cx));
    serve_and_load(shell, &hosts[key].host, thread, cx);
}

fn reject_auth(
    hosts: &std::collections::HashMap<HostKey, WorkspaceHost>,
    key: &HostKey,
    cx: &mut Driver,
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

fn send_to_panes(shell: &Model<AppShell>, texts: &[&str], cx: &mut Driver) {
    let panes = shell.read_with(cx, |shell, cx| shell.column.as_ref().unwrap().panes(cx));
    for (pane, text) in panes.iter().zip(texts) {
        type_into(pane, cx);
        cx.type_text(text);
        cx.keys("enter");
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

fn send_toast(host: &MountedShell, toast: tcode_protocol::RuntimeToast, cx: &mut Driver) {
    host.send1(
        Topic::RuntimeEvents,
        ServerEvent::Runtime(tcode_protocol::RuntimeNotification::Toast(toast)),
    );
    draw(cx);
    cx.flush();
    draw(cx);
}

#[test]
fn a_host_refused_or_gone_leaves_a_panes_conversation_and_re_pairing_restores_it() {
    let cx = &mut crate::test_frames::TestPage::new();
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
    let [pane_a, pane_b]: [Model<ThreadPanel>; 2] = shell
        .read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx))
        .try_into()
        .expect("two panes");
    let chat_a = pane_a.read_with(cx, |p, _| p.chat());
    type_into(&pane_a, cx);
    cx.type_text("half a thought");
    draw(cx);
    let link_a = a.read_with(cx, |s, _| s.connection_state());
    let _ = sent(&hosts[&key_a].host);
    let a_unchanged = |cx: &mut Driver| {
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
    click_settle("sidebar-strip-host-b", cx);
    let again = bounds("sidebar-pair-again", cx);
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
    cx.click_at(again.center(), Default::default());
    pair_with(&shell, &client, saved_machine("host-b", true), cx);
    assert_eq!(linked(&shell, cx), [key_a.clone(), key_b.clone()]);
    let b = store_on(&shell, "host-b", cx);
    paired_again.come_up(&b, Vec::new(), None, cx);
    settle(cx);
    assert!(!bound("sidebar-pair-again", cx));
    assert!(b.read_with(cx, |s, _| s.connection_state().is_connected()));
    a_unchanged(cx);

    cx.update(|w, cx| shell.update(cx, |s, cx| s.hide_host("host-b", true, w, cx)));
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

#[test]
fn park_and_reconnect_reach_every_host() {
    let cx = &mut crate::test_frames::TestPage::new();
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

#[test]
fn only_the_columns_host_offers_and_accepts_drafts() {
    let cx = &mut crate::test_frames::TestPage::new();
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
    cx.flush();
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

#[test]
fn a_cold_start_reopens_the_thread_on_the_host_it_showed() {
    let cx = &mut crate::test_frames::TestPage::new();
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
    let restored = |cx: &mut Driver| {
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

#[test]
fn pairing_selects_the_new_group_machine_or_space_beside_the_open_ones() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let (shell, hosts, client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false)],
        Default::default(),
        1200.,
    );
    let solo = store_on(&shell, "solo", cx);
    hosts[&remote("solo")].come_up(&solo, Vec::new(), None, cx);

    let _b = WorkspaceHost::offer(&client, "host-b", cx);
    let _c = WorkspaceHost::offer(&client, "host-c", cx);
    pair_with(&shell, &client, saved_machine("host-b", true), cx);
    assert_eq!(view(&shell, cx).selected, group_scope("group"));
    assert_eq!(view(&shell, cx).visible, [remote("host-b")]);
    assert_eq!(route(&shell, cx), Route::Chat);

    pair_with(&shell, &client, saved_machine("host-c", false), cx);
    assert_eq!(view(&shell, cx).selected, host_scope("host-c"));

    let _d = WorkspaceHost::offer(&client, "host-d", cx);
    pair_with(
        &shell,
        &client,
        tcode_client::pairing::PairedHost {
            space_id: Some("space".into()),
            space_name: Some("Shared".into()),
            ..saved_machine("host-d", false)
        },
        cx,
    );
    assert_eq!(view(&shell, cx).selected, host_scope("host-d"));
    assert_eq!(
        linked(&shell, cx),
        ["solo", "host-b", "host-c", "host-d"].map(remote)
    );
    assert_eq!(store_of(&shell, cx), solo, "the conversation stays");
}

#[test]
fn saved_machines_open_and_close_with_the_list_and_leave_the_scope_alone() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let (shell, hosts, client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false)],
        scoped(host_scope("solo")),
        1200.,
    );
    let solo = store_on(&shell, "solo", cx);
    hosts[&remote("solo")].come_up(&solo, Vec::new(), None, cx);

    let _b = WorkspaceHost::offer(&client, "host-b", cx);
    client.remember_host(saved_machine("host-b", true)).unwrap();
    draw(cx);
    assert_eq!(linked(&shell, cx), ["solo", "host-b"].map(remote));
    assert_eq!(view(&shell, cx).visible, [remote("solo")]);
    assert_eq!(store_of(&shell, cx), solo);

    client.remove_host("host-b").unwrap();
    draw(cx);
    assert_eq!(linked(&shell, cx), [remote("solo")]);
    assert_eq!(store_on(&shell, "solo", cx), solo);
}

fn click_on_machines(shell: &Model<AppShell>, row: &'static str, cx: &mut Driver) {
    ws_upd(shell, cx, |s, cx| s.go(Destination::Hosts, cx));
    settle(cx);
    click_settle(row, cx);
}

#[test]
fn a_scope_and_its_machine_filter_the_list_and_disconnect_nothing() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    reduce_motion(cx);
    let mut c = saved_machine("host-c", true);
    c.groups = vec![crate::test_client::host_group("other")];
    let (shell, hosts, client, cx) = mount_workspace(
        cx,
        two_hosts().into_iter().chain([c]).collect(),
        Default::default(),
        1600.,
    );
    for host in ["host-a", "host-b", "host-c"] {
        hosts[&remote(host)].come_up(&store_on(&shell, host, cx), Vec::new(), None, cx);
    }
    let a = store_on(&shell, "host-a", cx);
    hosts[&remote("host-a")].host.send([panes_index(&[])]);
    a.update(cx, |s, cx| s.show_thread("thread-1".into(), cx));
    serve_and_load(&shell, &hosts[&remote("host-a")].host, "thread-1", cx);
    assert_eq!(view(&shell, cx).selected, WorkspaceScope::All);
    let all = ["host-a", "host-b", "host-c"].map(remote);
    assert_eq!(view(&shell, cx).visible, all);

    click_on_machines(&shell, "host-group-other", cx);
    assert_eq!(view(&shell, cx).visible, [remote("host-c")]);
    click_on_machines(&shell, "host-host-b-in-group", cx);
    assert!(!bound("host-host-b-in-group", cx), "the page is left");
    assert_eq!(view(&shell, cx).visible, [remote("host-b")]);
    assert_eq!(linked(&shell, cx), all);
    assert_eq!(store_of(&shell, cx), a);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    let kept = client.load_preferences().unwrap().workspace.unwrap();
    assert_eq!(kept.scope, Some(group_scope("group")));
    assert_eq!(kept.machine.as_deref(), Some("host-b"));

    a.update(cx, |s, cx| s.show_thread("thread-2".into(), cx));
    draw(cx);
    let shown = view(&shell, cx);
    assert_eq!(shown.selected, group_scope("group"));
    assert_eq!(
        shown.visible,
        ["host-a", "host-b"].map(remote),
        "opening a thread of a machine in the scope only clears the machine"
    );
    store_on(&shell, "host-c", cx).update(cx, |s, cx| s.start_scratch_draft(cx));
    cx.flush();
    ack_draft(&hosts[&remote("host-c")].host, "draft");
    cx.flush();
    draw(cx);
    assert_eq!(view(&shell, cx).selected, group_scope("other"));
}

#[test]
fn messages_name_the_selected_group_to_its_machines_alone() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let (shell, hosts, _client, cx) = mount_workspace(
        cx,
        vec![saved_machine("host-a", true), saved_machine("solo", false)],
        Default::default(),
        1200.,
    );
    let named = |host: &str, cx: &mut Driver| {
        let store = store_on(&shell, host, cx);
        let host = &hosts[&remote(host)].host;
        let _ = sent(host);
        host.observed.borrow_mut().clear();
        store.update(cx, |s, _| {
            let _ = s.host_link().dispatch(Command::RefreshProviderUsage);
        });
        cx.flush();
        host.drain_observed();
        host.observed
            .borrow()
            .iter()
            .find(|message| matches!(message.payload, ClientPayload::Command(_)))
            .expect("the command is sent")
            .group
            .clone()
    };
    for host in ["host-a", "solo"] {
        hosts[&remote(host)].come_up(&store_on(&shell, host, cx), Vec::new(), None, cx);
    }
    assert_eq!(named("host-a", cx), None, "every group");
    ask(HostRequest::Scope(group_scope("group")), cx);
    assert_eq!(named("host-a", cx).as_deref(), Some("group"));
    assert_eq!(named("solo", cx), None);
    ask(HostRequest::Scope(WorkspaceScope::All), cx);
    assert_eq!(named("host-a", cx), None);
}

#[test]
fn a_machine_hidden_here_is_not_linked_until_it_is_shown_again() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let preferences: tcode_client::host::ClientPreferences = serde_json::from_str(
        r#"{"workspace": {"scope": {"kind": "group", "group_id": "group"}, "hosts": [{"host_id": "host-a"}], "left": ["host-b"]}}"#,
    )
    .unwrap();
    let (shell, _hosts, _client, cx) = mount_workspace(cx, two_hosts(), preferences, 1200.);
    assert_eq!(linked(&shell, cx), [remote("host-a")]);
    let toggle = |cx: &mut Driver| {
        click_on_machines(&shell, "host-menu-host-b-group", cx);
        let item = (0..8)
            .map(|index| &*format!("menu-item-{index}").leak())
            .filter(|item| bound(item, cx))
            .last()
            .expect("the machine's menu");
        click_settle(item, cx);
    };
    toggle(cx);
    assert_eq!(linked(&shell, cx), ["host-a", "host-b"].map(remote));
    assert_eq!(view(&shell, cx).visible, ["host-a", "host-b"].map(remote));
    toggle(cx);
    assert_eq!(linked(&shell, cx), [remote("host-a")]);
    assert_eq!(view(&shell, cx).visible, [remote("host-a")]);
}

#[test]
fn joining_a_group_on_this_desktop_links_its_machines_and_selects_it() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let client = Rc::new(TestHost::named("desk", "desk"));
    let desktop: Rc<dyn ClientHost> = client.clone();
    let (shell, _local, cx) = mount_with(cx, Some(desktop));
    assert_eq!(view(&shell, cx).selected, WorkspaceScope::Local);
    *client.machine.borrow_mut() = (
        Some("desk".into()),
        vec![tcode_client::host::LocalGroup {
            id: "group".into(),
            name: "Home".into(),
            direct: false,
        }],
    );
    let _nas = WorkspaceHost::offer(&client, "nas", cx);
    client.remember_host(saved_machine("nas", true)).unwrap();
    cx.flush();
    draw(cx);
    assert_eq!(view(&shell, cx).selected, group_scope("group"));
    assert_eq!(linked(&shell, cx), [HostKey::Local, remote("nas")]);
    let strip: Vec<HostKey> = view(&shell, cx)
        .strip
        .into_iter()
        .map(|entry| entry.key)
        .collect();
    assert_eq!(strip, [remote("nas"), HostKey::Local]);

    click_on_machines(&shell, "hosts-local", cx);
    assert_eq!(view(&shell, cx).visible, [HostKey::Local]);
    assert_eq!(linked(&shell, cx), [HostKey::Local, remote("nas")]);
}

#[test]
fn a_relaunch_on_a_thread_outside_the_scope_keeps_the_scope() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let (shell, _hosts, _client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false), saved_machine("host-b", true)],
        tcode_client::host::ClientPreferences {
            navigation: Some(
                serde_json::json!({ "history": ["threads", "thread"], "thread": { "host": "solo", "session_id": "thread-1" }, "panel": "diff" }),
            ),
            ..scoped(group_scope("group"))
        },
        1200.,
    );
    assert_eq!(store_of(&shell, cx), store_on(&shell, "solo", cx));
    assert_eq!(view(&shell, cx).selected, group_scope("group"));
}

#[test]
fn a_desktop_launch_starts_on_the_kept_scopes_machine() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    for (saved, starts_on, links) in [
        (
            vec![saved_machine("studio", false)],
            remote("studio"),
            vec![HostKey::Local, remote("studio")],
        ),
        (Vec::new(), HostKey::Local, vec![HostKey::Local]),
    ] {
        let mut preferences = scoped(host_scope("studio"));
        preferences.workspace.as_mut().unwrap().machine = Some("studio".into());
        let client = Rc::new(
            TestHost::named("tablet", "tablet")
                .with_hosts(saved.clone())
                .with_preferences(preferences),
        );
        let _machines: Vec<_> = saved
            .iter()
            .map(|h| WorkspaceHost::offer(&client, &h.host_id, cx))
            .collect();
        let desktop: Rc<dyn ClientHost> = client.clone();
        let (shell, _local, cx) = mount_with(cx, Some(desktop));
        assert_eq!(linked(&shell, cx), links);
        assert_eq!(pane_hosts(&shell, cx), [starts_on]);
    }
}

#[test]
fn an_unmentionable_thread_still_splits_the_pane_over_the_card() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (a, b) = two_host_keys();
    let card = bounds("composer-card", cx);
    let edge = fuju::Point::new(card.right() - 2., card.center().y);
    drag_row("sidebar-thread-host-b/thread-2", edge, cx);
    assert!(bound("pane-drop-indicator", cx));
    cx.release(edge, PointerButton::Primary, Default::default());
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

#[test]
fn another_machines_thread_is_mentioned_with_its_machine() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (a, _) = two_host_keys();
    serve_mention_composer(&hosts[&a].host, "thread-1", false);
    settle(cx);
    let pane = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx)[0].clone());
    type_into(&pane, cx);
    cx.type_text("@thread-2");
    settle(cx);
    click("menu-row-1", cx);
    settle(cx);
    let card = bounds("composer-card", cx);
    let into = fuju::Point::new(card.left() + 16., card.top() + 24.);
    drag_row("sidebar-thread-host-b/thread-2", into, cx);
    assert!(!bound("pane-drop-indicator", cx));
    cx.release(into, PointerButton::Primary, Default::default());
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

#[test]
fn a_long_mention_of_another_machines_thread_keeps_its_machine_inside_a_narrow_composer() {
    let cx = &mut crate::test_frames::TestPage::new();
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
    cx.type_text("@thread-2");
    settle(cx);
    click("menu-row-1", cx);
    settle(cx);
    cx.resize(fuju::Size::new(330., 852.));
    settle(cx);
    let card = bounds("composer-card", cx);
    let machine = bounds("mention-machine", cx);
    assert!(
        machine.right() <= card.right(),
        "the machine ({machine:?}) stays inside the composer ({card:?})"
    );
}

#[test]
fn every_mention_row_keeps_its_title_inside_a_narrow_menu() {
    let cx = &mut crate::test_frames::TestPage::new();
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
    cx.type_text("@thread-");
    settle(cx);
    cx.resize(fuju::Size::new(330., 852.));
    settle(cx);
    let rows: Vec<_> = (0..8)
        .filter_map(|index| {
            let row = cx.bounds(Box::leak(format!("menu-row-{index}").into_boxed_str()))?;
            let title = cx.bounds(Box::leak(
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

#[test]
fn a_bare_link_beside_belongs_to_its_conversations_machine_and_is_copied_with_it() {
    let cx = &mut crate::test_frames::TestPage::new();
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
    cx.flush();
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
    cx.press(chip.center(), PointerButton::Secondary, Default::default());
    cx.release(chip.center(), PointerButton::Secondary, Default::default());
    settle(cx);
    let last = (0..8)
        .filter(|index| cx.bounds(format!("menu-item-{index}").leak()).is_some())
        .last()
        .expect("the chip's menu");
    click(format!("menu-item-{last}").leak(), cx);
    settle(cx);
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("a copied link");
    assert_eq!(copied, "tcode-thread://thread-2@host-b");

    type_into(&panes[0], cx);
    cx.type_text(&copied);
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
    cx.flush();
    settle(cx);
    assert!(b.read_with(cx, |s, _| s.is_thread_open("thread-2")));
    assert!(!a.read_with(cx, |s, _| s.is_thread_open("thread-2")));
}

#[test]
fn a_thread_of_another_host_opens_beside_and_each_pane_sends_to_its_own() {
    let cx = &mut crate::test_frames::TestPage::new();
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

#[test]
fn a_relaunch_returns_to_the_current_panes_host() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    let (key_a, key_b) = two_host_keys();
    let returns_to = |cx: &mut Driver| {
        cx.update(|_, cx| {
            cx.global::<crate::remote::ClientAttachment>()
                .host()
                .last_host_id()
                .map(HostKey::Remote)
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

#[test]
fn a_view_only_machines_thread_takes_no_message() {
    let cx = &mut crate::test_frames::TestPage::new();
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

#[test]
fn the_palette_lists_each_hosts_threads_under_its_name_and_acts_on_that_host() {
    let cx = &mut crate::test_frames::TestPage::new();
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
            cx.bounds(format!("palette-caption-{caption}").leak())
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

#[test]
fn a_message_search_asks_every_host_and_opens_a_hit_on_its_own() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let key_b = remote("host-b");
    search_palette(&shell, "zebra", cx);
    cx.advance(Duration::from_millis(200));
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
            cx.bounds(format!("palette-caption-{caption}").leak())
                .is_some(),
            "{caption}"
        );
    }
    click("palette-row-1", cx);
    serve_and_load(&shell, &hosts[&key_b].host, "thread-2", cx);
    assert_eq!(pane_hosts(&shell, cx), [key_b]);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-2".into())]);
}

#[test]
fn a_search_answer_for_an_earlier_query_is_not_listed() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let host = &hosts[&remote("host-a")].host;
    search_palette(&shell, "zebra", cx);
    cx.advance(Duration::from_millis(200));
    draw(cx);
    let [earlier] = search_queries(host, "zebra")[..] else {
        panic!("the first query is asked")
    };
    cx.type_text("s");
    cx.advance(Duration::from_millis(200));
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

#[test]
fn a_hosts_toast_names_it_and_its_operations_stay_its_own() {
    let cx = &mut crate::test_frames::TestPage::new();
    use tcode_protocol::{
        ProviderUpdateAvailable, ProviderUpdateRun, RuntimeOperationId, RuntimeToast,
    };
    let _g = locale();
    let (_shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let (key_a, key_b) = two_host_keys();
    let says =
        |cx: &mut Driver, text: &str| cx.bounds(format!("toast-says-{text}").leak()).is_some();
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

#[test]
fn clearing_the_toasts_takes_those_past_the_visible_ones_and_gives_the_keyboard_back() {
    let cx = &mut crate::test_frames::TestPage::new();
    use tcode_protocol::{RuntimeOperationId, RuntimeToast};
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let fail = |operation, cx: &mut Driver| {
        send_toast(
            &host,
            RuntimeToast::AcpInstallFailed {
                operation: RuntimeOperationId(operation),
                name: format!("agent-{operation}"),
                detail: "no network".into(),
            },
            cx,
        );
    };
    let hover = |cx: &mut Driver| {
        let toast = bounds("wide-toast", cx).center();
        cx.move_to(toast, Default::default());
        settle(cx);
    };
    fail(0, cx);
    hover(cx);
    assert!(
        !bound("clear-notifications", cx),
        "one toast has its own close button"
    );
    for operation in 1..6 {
        fail(operation, cx);
    }
    hover(cx);
    click("clear-notifications", cx);
    for _ in 0..20 {
        cx.advance(std::time::Duration::from_millis(50));
        settle(cx);
    }
    assert!(!bound("wide-toast", cx));
    assert!(!bound("clear-notifications", cx));
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
}

#[test]
fn a_hosts_tcode_update_toast_opens_its_about_page_and_stays_away_while_that_shows() {
    let cx = &mut crate::test_frames::TestPage::new();
    use tcode_protocol::{RuntimeNotice, RuntimeNotification};
    let _g = locale();
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1200.);
    crate::set_locale(crate::LANGUAGE_ENGLISH);
    let (key_a, key_b) = two_host_keys();
    let says = |host: &HostKey, version: &str, cx: &mut Driver| {
        hosts[host].host.send1(
            Topic::RuntimeEvents,
            ServerEvent::Runtime(RuntimeNotification::Notice(
                RuntimeNotice::TcodeUpdateAvailable {
                    version: version.into(),
                },
            )),
        );
        settle(cx);
        cx.bounds(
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
#[test]
fn stopping_a_plugin_change_from_its_toast_ends_the_command_it_started() {
    let cx = &mut crate::test_frames::TestPage::new();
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

#[test]
fn a_failed_git_actions_toast_gives_its_detail_and_retries_the_same_action() {
    let cx = &mut crate::test_frames::TestPage::new();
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

#[test]
fn settings_set_the_machine_of_the_chosen_tab_and_this_device_on_its_own() {
    let cx = &mut crate::test_frames::TestPage::new();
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
    click("settings-nav-threads", cx);
    click("delete-confirm", cx);
    assert_eq!((patches(&hosts[&key_a]), patches(&hosts[&key_b])), (0, 1));

    click("settings-machine-host-a", cx);
    settle(cx);
    click("delete-confirm", cx);
    assert_eq!((patches(&hosts[&key_a]), patches(&hosts[&key_b])), (1, 0));

    assert!(!bound("settings-nav-general", cx));
    click("settings-machine-local", cx);
    settle(cx);
    assert!(!bound("settings-nav-threads", cx));
    click("settings-nav-general", cx);
    click("device-name-field", cx);
    cx.type_text(" desk");
    assert_eq!(
        client.preferences.borrow().device_name.as_deref(),
        Some("tablet desk")
    );
    assert_eq!((patches(&hosts[&key_a]), patches(&hosts[&key_b])), (0, 0));

    resize(cx, 393.);
    settle(cx);
    click("settings-machine-host-a", cx);
    click("settings-nav-threads", cx);
    settle(cx);
    click("delete-confirm", cx);
    assert_eq!((patches(&hosts[&key_a]), patches(&hosts[&key_b])), (1, 0));

    reject_auth(&hosts, &key_b, cx);
    resize(cx, 1200.);
    settle(cx);
    click("settings-machine-host-b", cx);
    settle(cx);
    assert!(bound("settings-unserved", cx));
    assert!(!bound("delete-confirm", cx));
}

#[test]
fn a_new_thread_with_none_current_starts_on_the_host_picked() {
    let cx = &mut crate::test_frames::TestPage::new();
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
    cx.flush();
    settle(cx);
    assert_eq!(store_of(&shell, cx), b, "the column goes to B");
    assert_eq!(pane_threads(&shell, cx), [Some("draft".into())]);
}

#[test]
fn the_flat_plus_starts_in_the_most_recent_writable_project() {
    let cx = &mut crate::test_frames::TestPage::new();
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

#[test]
fn repairing_rebuilds_a_link_the_machine_rejected() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let (shell, host, client, cx) = mount_restored(cx, &["threads"], true);
    let rejected = tcode_client::ConnectionState::Offline {
        reason: tcode_client::ConnectionFailure::AuthenticationRejected,
    };
    host.states.send_blocking(rejected.clone()).unwrap();
    cx.flush();
    assert_eq!(
        store_of(&shell, cx).read_with(cx, |s, _| s.connection_state()),
        rejected
    );
    let saved = client.hosts.borrow()[0].clone();
    client
        .fallback_transports
        .borrow_mut()
        .push(transport_pair().0);
    let open = |host, cx: &mut Driver| {
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                s.open_host(AttachmentTarget::Remote(Box::new(host)), w, cx)
            })
        });
        cx.flush();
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
    client.remember_host(member.clone()).unwrap();
    open(member, cx);
    assert!(
        client.fallback_transports.borrow().is_empty(),
        "a space membership replaces the full link"
    );
}

#[test]
fn connecting_from_the_hosts_panel_releases_its_entity_before_attachment() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let studio = saved_machine("studio", false);
    let (shell, _hosts, _client, cx) =
        mount_workspace(cx, vec![studio.clone()], Default::default(), 393.);
    ws_upd(&shell, cx, |s, cx| s.go(Destination::Hosts, cx));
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

#[test]
fn a_local_host_that_does_not_start_is_shown_and_retried() {
    let cx = &mut crate::test_frames::TestPage::new();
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
        let window_state = cx.model(|_| WindowState::default());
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
    resize(cx, 1024.);
    let attached = |cx: &mut Driver| {
        shell.read_with(cx, |s, cx| {
            s.store(cx)
                .map(|st| st.read(cx).remote_host_id().map(str::to_owned))
        })
    };
    let open_machines = |cx: &mut Driver| {
        ws_upd(&shell, cx, |s, cx| s.go(Destination::Hosts, cx));
        settle(cx);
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
        linked(&shell, cx),
        [HostKey::Local, remote("studio")],
        "retrying This machine opens it beside the others once it starts"
    );
    let store = shell
        .read_with(cx, |s, _| s.local_store())
        .expect("the local host opens");
    crate::store::tests::seed_full_scope(&store, &local_incoming, Vec::new(), cx);
    open_machines(cx);
    assert!(!bound("hosts-local-failure", cx));
}

#[test]
fn a_moving_projects_thread_cannot_send_and_another_hosts_still_does() {
    let cx = &mut crate::test_frames::TestPage::new();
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

#[test]
fn a_bare_link_in_a_brief_beside_is_copied_with_its_conversations_machine() {
    let cx = &mut crate::test_frames::TestPage::new();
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
    cx.flush();
    settle(cx);
    let panes = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().panes(cx));
    click("thread-brief-start-1", cx);
    settle(cx);
    type_into(&panes[0], cx);
    assert_eq!(store_of(&shell, cx), a, "A's pane is the current one");

    let chip = bounds("markdown-mention", cx);
    cx.press(chip.center(), PointerButton::Secondary, Default::default());
    cx.release(chip.center(), PointerButton::Secondary, Default::default());
    settle(cx);
    let last = (0..8)
        .filter(|index| cx.bounds(format!("menu-item-{index}").leak()).is_some())
        .last()
        .expect("the chip's menu");
    click(format!("menu-item-{last}").leak(), cx);
    settle(cx);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("tcode-thread://thread-2@host-b".into())
    );
}

#[test]
fn a_draft_whose_project_moved_opens_a_draft_in_the_project_on_the_other_machine() {
    let cx = &mut crate::test_frames::TestPage::new();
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

#[test]
fn a_thread_header_in_a_window_of_several_machines_names_its_machine() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    reduce_motion(cx);
    let (shell, hosts, cx) = a_thread_of_a_beside_b(cx, 1600.);
    threads_in_a_project(&hosts, cx);
    settle(cx);
    assert!(
        cx.bounds("chat-crumb").is_some(),
        "the thread's project is shown in its header"
    );
    assert!(
        cx.bounds("chat-crumb-machine").is_some(),
        "the header names the machine the thread is on"
    );
    let b = store_on(&shell, "host-b", cx);
    open_pane_on(&shell, &hosts, &b, &remote("host-b"), "thread-1", cx);
    assert!(bound("chat-crumb-machine", cx));
    assert!(!bound("chat-host", cx), "beside another machine's, once");
}

#[test]
fn the_phone_opens_the_tightest_limit_and_then_the_view_last_chosen() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let (shell, hosts, _client, cx) = mount_workspace(cx, two_hosts(), Default::default(), 393.);
    reduce_motion(cx);
    let (key_a, key_b) = two_host_keys();
    let (a, b) = two_stores(&shell, cx);
    for (key, store, used_percent) in [(&key_a, &a, 20.), (&key_b, &b, 80.)] {
        hosts[key].come_up(store, Vec::new(), None, cx);
        let usage = tcode_core::usage::ProviderUsage {
            fetched_at: store.read_with(cx, |store, cx| store.host_now_secs(cx)),
            windows: vec![tcode_core::usage::UsageWindow {
                kind: tcode_core::usage::UsageWindowKind::Weekly,
                scope: None,
                used_percent,
                resets_at: None,
            }],
            ..Default::default()
        };
        hosts[key].host.send([(
            Topic::Providers,
            ServerEvent::ProvidersReplaced(Box::new(tcode_protocol::ProvidersStatus {
                provider_usage: [("codex".to_owned(), usage)].into(),
                ..Default::default()
            })),
        )]);
    }
    settle(cx);
    assert_eq!(store_of(&shell, cx), a);
    for host in hosts.values() {
        heard(host, cx);
    }
    let rereads = |key: &HostKey| {
        sent(&hosts[key].host)
            .iter()
            .filter(|p| matches!(p, ClientPayload::Command(Command::RefreshProviderUsage)))
            .count()
    };

    click_settle("compact-usage", cx);
    assert_eq!(dest(&shell, cx), Destination::Usage);
    assert!(!bound("usage-period", cx), "the limits have no period");
    assert_eq!((rereads(&key_a), rereads(&key_b)), (0, 1));

    click_settle("usage-view", cx);
    assert!(bound("usage-period", cx), "the middle view is the tokens");
    ws_upd(&shell, cx, |s, cx| s.back(cx));
    settle(cx);
    click_settle("compact-usage", cx);
    assert!(bound("usage-period", cx), "the view chosen last is kept");
}

#[test]
fn the_usage_window_opens_on_the_limits_of_every_machine() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    let (shell, hosts, _client, cx) = mount_workspace(cx, two_hosts(), Default::default(), 1200.);
    reduce_motion(cx);
    let (key_a, key_b) = two_host_keys();
    let (a, b) = two_stores(&shell, cx);
    hosts[&key_a].come_up(&a, Vec::new(), None, cx);
    hosts[&key_b].come_up(&b, Vec::new(), None, cx);
    settle(cx);
    for host in hosts.values() {
        heard(host, cx);
    }
    ws_upd(&shell, cx, |s, cx| s.open_usage(cx));
    settle(cx);
    for key in [&key_a, &key_b] {
        let rereads = sent(&hosts[key].host)
            .iter()
            .filter(|p| matches!(p, ClientPayload::Command(Command::RefreshProviderUsage)))
            .count();
        assert_eq!(rereads, 1);
    }
}

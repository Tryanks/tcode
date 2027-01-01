use std::cell::RefCell;

use crate::test_frames::{Driver, TestPage};
use tcode_client::host::Transport;

use tcode_protocol::{
    ClientPayload, Command, IndexSnapshot, ServerEvent, Topic, decode_client_line,
};

use super::*;
use crate::test_client::{TestHost, paired_host, push_ack, push_event, push_query, transport_pair};

mod compact_agent;
mod docked_panel;

struct MountedShell {
    outgoing: async_channel::Receiver<String>,
    observed: RefCell<Vec<tcode_protocol::ClientMessage>>,
    incoming: async_channel::Sender<String>,
    states: async_channel::Sender<tcode_client::ConnectionState>,
}

impl MountedShell {
    fn pair() -> (Transport, Self) {
        let (transport, outgoing, incoming, states) = transport_pair();
        (
            transport,
            Self {
                outgoing,
                observed: RefCell::new(Vec::new()),
                incoming,
                states,
            },
        )
    }

    fn send(&self, events: impl IntoIterator<Item = (Topic, ServerEvent)>) {
        for (topic, event) in events {
            push_event(&self.incoming, topic, event);
        }
    }

    fn send1(&self, topic: Topic, event: ServerEvent) {
        push_event(&self.incoming, topic, event);
    }

    fn drain_observed(&self) {
        while let Ok(line) = self.outgoing.try_recv() {
            self.observed
                .borrow_mut()
                .push(decode_client_line(&line).unwrap());
        }
    }
}

fn returning_client(
    saved: tcode_client::pairing::PairedHost,
    transport: Transport,
    preferences: tcode_client::host::ClientPreferences,
    machine_exists: bool,
    outbox: Option<std::sync::Arc<dyn tcode_client::outbox::Storage>>,
) -> Rc<TestHost> {
    let mut client = TestHost::named("returning phone", "returning-phone")
        .with_hosts(if machine_exists {
            vec![saved.clone()]
        } else {
            Vec::new()
        })
        .with_preferences(preferences)
        .with_last_host_id(saved.host_id.clone())
        .with_transports(vec![transport]);
    client.expect_host_id = Some(saved.host_id);
    client.outbox = outbox;
    client.pair_error = Some("a cold start must reuse the saved pairing");
    Rc::new(client)
}

fn mount_restored<'a>(
    cx: &'a mut TestPage,
    history: &[&str],
    machine_exists: bool,
) -> (Model<AppShell>, MountedShell, Rc<TestHost>, &'a mut Driver) {
    cx.update(crate::window_seam::force_mobile_layout);
    mount_restored_at_width(cx, history, machine_exists, 393., "plan")
}

fn mount_restored_at_width<'a>(
    cx: &'a mut TestPage,
    history: &[&str],
    machine_exists: bool,
    width: f32,
    panel: &str,
) -> (Model<AppShell>, MountedShell, Rc<TestHost>, &'a mut Driver) {
    mount_restored_with_outbox(cx, history, machine_exists, width, panel, None)
}

fn open_shell_window(
    width: Option<f32>,
    cx: &mut TestPage,
    setup: impl FnOnce(&mut Surface, &mut ModelCx<AppShell>) -> AppShell + 'static,
) -> (Model<AppShell>, &mut Driver) {
    let mounted = Rc::new(RefCell::new(None));
    let capture = mounted.clone();
    let build = move |window: &mut Surface, cx: &mut ModelCx<crate::overlay::Root>| {
        let shell = cx.model(|cx| setup(window, cx));
        *capture.borrow_mut() = Some(shell.clone());
        crate::overlay::Root::new(shell, window, cx)
    };
    let cx = match width {
        Some(w) => {
            let window = cx.open_window(fuju::Size::new(w, 852.), build);
            Driver::from_window(window.into(), cx).into_mut()
        }
        None => cx.mount(build).1,
    };
    let shell = mounted.borrow_mut().take().unwrap();
    cx.update(|window, cx| set_back_target(&shell, cx));
    (shell, cx)
}

fn attach_remote_client(client: Rc<TestHost>, cx: &mut TestPage) {
    let client: Rc<dyn ClientHost> = client;
    cx.update(|cx| {
        cx.set_global(crate::remote::ClientAttachment::new(
            client,
            false,
            request_host,
        ))
    });
}

fn mount_restored_with_outbox<'a>(
    cx: &'a mut TestPage,
    history: &[&str],
    machine_exists: bool,
    width: f32,
    panel: &str,
    outbox: Option<std::sync::Arc<dyn tcode_client::outbox::Storage>>,
) -> (Model<AppShell>, MountedShell, Rc<TestHost>, &'a mut Driver) {
    cx.update(crate::test_client::init);
    let mut saved = paired_host("last-host", "Last machine");
    saved.addrs = vec!["127.0.0.1:47503".into()];
    saved.last_connected_unix = Some(1);
    let (transport, shell_host) = MountedShell::pair();
    let prefs = tcode_client::host::ClientPreferences {
        navigation: Some(serde_json::json!({
            "history": history, "host_id": "last-host", "session_id": "thread-a", "panel": panel
        })),
        workspace: Some(tcode_client::host::WorkspacePreference {
            scope: Some(tcode_client::host::WorkspaceScope::Host {
                host_id: "last-host".into(),
            }),
            hosts: vec![tcode_client::host::WorkspaceHost {
                host_id: "last-host".into(),
                collapsed: false,
            }],
            hidden: Vec::new(),
            machine: None,
        }),
        ..Default::default()
    };
    let client = returning_client(saved, transport, prefs, machine_exists, outbox);
    attach_remote_client(client.clone(), cx);
    let (shell, cx) = open_shell_window(Some(width), cx, move |window, cx| {
        let state = cx.model(|_| WindowState::default());
        AppShell::new(
            state,
            ShellSetup {
                restore_navigation: true,
                ..Default::default()
            },
            window,
            cx,
        )
    });
    if let Some(store) = shell.read_with(cx, |shell, cx| shell.store(cx)) {
        crate::store::tests::seed_full_scope(&store, &shell_host.incoming, Vec::new(), cx);
    }
    draw(cx);
    (shell, shell_host, client, cx)
}

struct WorkspaceHost {
    host: MountedShell,
    wakes: async_channel::Receiver<tcode_client::recovery::Wake>,
}

impl WorkspaceHost {
    fn offer(client: &TestHost, host_id: &str, cx: &mut TestPage) -> Self {
        let (to_host, requests) = tcode_client::outgoing::channel();
        let (forward, outgoing) = async_channel::unbounded();
        let (incoming, from_host) = async_channel::unbounded();
        let (states, state) = async_channel::unbounded();
        let wakes = requests.wake.clone();
        cx.executor()
            .spawn(async move {
                while let Ok(line) = requests.recv().await {
                    if tcode_client::outgoing::subscription_key(&line).is_none() {
                        requests.sent(&line);
                    }
                    if forward.send(line).await.is_err() {
                        break;
                    }
                }
            })
            .detach();
        client.offer_transport(
            host_id,
            Transport {
                originals: None,
                to_host,
                from_host,
                state,
                current_host: None,
            },
        );
        Self {
            host: MountedShell {
                outgoing,
                observed: RefCell::new(Vec::new()),
                incoming,
                states,
            },
            wakes,
        }
    }

    fn come_up(
        &self,
        store: &Model<WorkspaceStore>,
        projects: Vec<tcode_core::project::Project>,
        last_project_id: Option<&str>,
        cx: &mut Driver,
    ) {
        self.come_up_as(store, projects, last_project_id, false, cx);
    }

    fn come_up_as(
        &self,
        store: &Model<WorkspaceStore>,
        projects: Vec<tcode_core::project::Project>,
        last_project_id: Option<&str>,
        view_only: bool,
        cx: &mut Driver,
    ) {
        crate::store::tests::seed_scope_reply(
            store,
            &self.host.incoming,
            1,
            Vec::new(),
            view_only,
            cx,
        );
        self.host.send([
            (
                Topic::Settings,
                ServerEvent::SettingsSnapshot(tcode_core::settings::Settings {
                    last_project_id: last_project_id.map(str::to_owned),
                    ..Default::default()
                }),
            ),
            (
                Topic::Index,
                ServerEvent::IndexSnapshot(IndexSnapshot {
                    summary: Default::default(),
                    sessions: Vec::new(),
                    projects,
                }),
            ),
        ]);
        self.host
            .states
            .try_send(tcode_client::ConnectionState::Connected { path: None })
            .unwrap();
        draw(cx);
        cx.flush();
        draw(cx);
    }
}

fn saved_machine(host_id: &str, group: bool) -> tcode_client::pairing::PairedHost {
    let mut host = paired_host(host_id, host_id);
    host.addrs = vec!["127.0.0.1:47503".into()];
    if group {
        host.groups = vec![crate::test_client::host_group("group")];
    }
    host
}

fn mount_workspace(
    cx: &mut TestPage,
    saved: Vec<tcode_client::pairing::PairedHost>,
    preferences: tcode_client::host::ClientPreferences,
    width: f32,
) -> (
    Model<AppShell>,
    HashMap<HostKey, WorkspaceHost>,
    Rc<TestHost>,
    &mut Driver,
) {
    cx.update(crate::test_client::init);
    cx.update(crate::window_seam::force_mobile_layout);
    let client = Rc::new(
        TestHost::named("tablet", "tablet")
            .with_hosts(saved.clone())
            .with_preferences(preferences),
    );
    let hosts: HashMap<HostKey, WorkspaceHost> = saved
        .iter()
        .map(|host| {
            (
                remote(&host.host_id),
                WorkspaceHost::offer(&client, &host.host_id, cx),
            )
        })
        .collect();
    attach_remote_client(client.clone(), cx);
    let (shell, cx) = open_shell_window(None, cx, |window, cx| {
        let window_state = cx.model(|_| WindowState::default());
        AppShell::new(
            window_state,
            ShellSetup {
                restore_navigation: true,
                ..Default::default()
            },
            window,
            cx,
        )
    });
    cx.update(|window, _| window.activate_window());
    resize(cx, width);
    (shell, hosts, client, cx)
}

fn store_on(shell: &Model<AppShell>, host: &str, cx: &Driver) -> Model<WorkspaceStore> {
    let key = HostKey::Remote(host.into());
    shell.read_with(cx, |shell, _| {
        shell.link_of(&key).expect("linked").store.clone()
    })
}

fn view(shell: &Model<AppShell>, cx: &Driver) -> crate::scope::ScopeView {
    shell.read_with(cx, |shell, cx| {
        shell
            .sidebar
            .read(cx)
            .scope_view()
            .expect("the shell pushes the view")
            .clone()
    })
}

fn group_scope(id: &str) -> tcode_client::host::WorkspaceScope {
    tcode_client::host::WorkspaceScope::Group {
        group_id: id.into(),
    }
}

fn host_scope(id: &str) -> tcode_client::host::WorkspaceScope {
    tcode_client::host::WorkspaceScope::Host { host_id: id.into() }
}

fn scoped(scope: tcode_client::host::WorkspaceScope) -> tcode_client::host::ClientPreferences {
    tcode_client::host::ClientPreferences {
        workspace: Some(tcode_client::host::WorkspacePreference {
            scope: Some(scope),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn ask(request: HostRequest, cx: &mut Driver) {
    cx.update(|window, cx| request_host(request, window, cx));
    cx.flush();
    draw(cx);
}

fn linked(shell: &Model<AppShell>, cx: &Driver) -> Vec<HostKey> {
    shell.read_with(cx, |shell, _| shell.links.iter().map(Link::key).collect())
}

const INVITATION: &str = "tcode://pair?v=3&id=a5f3c6ea6ba6c5c5d0c4e2b7a5f3c6ea6ba6c5c5d0c4e2b7a5f3c6ea6ba6c5c5&secret=AAECAwQFBgcICQoLDA0ODw&traverse=off&port=47420";

fn pair_with(
    shell: &Model<AppShell>,
    client: &TestHost,
    admitted: tcode_client::pairing::PairedHost,
    cx: &mut Driver,
) {
    client.set_next_pair(admitted);
    if shell.read_with(cx, |shell, cx| shell.destination(cx)) != Destination::Pair {
        shell.update(cx, |shell, cx| shell.go(Destination::Pair, cx));
    }
    draw(cx);
    cx.type_text(INVITATION);
    crate::test_frames::draw_settled(cx);
    crate::test_frames::click_draw(cx, "hosts-pair-submit");
    assert!(client.pairs.borrow().is_none(), "the invitation is sent");
}

fn two_hosts() -> Vec<tcode_client::pairing::PairedHost> {
    vec![saved_machine("host-a", true), saved_machine("host-b", true)]
}

fn a_thread_of_a_beside_b(
    cx: &mut TestPage,
    width: f32,
) -> (
    Model<AppShell>,
    HashMap<HostKey, WorkspaceHost>,
    &mut Driver,
) {
    let (shell, hosts, _client, cx) = mount_workspace(cx, two_hosts(), Default::default(), width);
    cx.update(|_, cx| crate::shortcut::init(cx));
    for host in ["host-a", "host-b"] {
        hosts[&remote(host)].come_up(&store_on(&shell, host, cx), Vec::new(), None, cx);
        hosts[&remote(host)].host.send([panes_index(&[])]);
    }
    serve_thread(&hosts[&remote("host-a")].host, "thread-1");
    store_on(&shell, "host-a", cx).update(cx, |s, cx| s.show_thread("thread-1".into(), cx));
    await_loaded(&shell, "thread-1", cx);
    cx.flush();
    settle(cx);
    (shell, hosts, cx)
}

fn pane_hosts(shell: &Model<AppShell>, cx: &Driver) -> Vec<HostKey> {
    shell.read_with(cx, |shell, cx| {
        let column = shell.column.as_ref().expect("attached");
        column
            .all_panes(cx)
            .iter()
            .map(|pane| pane.read(cx).host(cx))
            .collect()
    })
}

fn named_hosts(shell: &Model<AppShell>, cx: &Driver) -> Vec<Option<SmolStr>> {
    shell.read_with(cx, |shell, cx| {
        let column = shell.column.as_ref().expect("attached");
        column
            .all_panes(cx)
            .iter()
            .map(|pane| {
                column
                    .handed
                    .get(&pane.read(cx).chat().id())
                    .and_then(|handed| handed.host.clone())
            })
            .collect()
    })
}

fn tap_composer_field(cx: &mut Driver) {
    let card = bounds("composer-card", cx);
    tap(fuju::Point::new(card.center().x, card.top() + 24.), cx);
}

fn type_into(pane: &Model<ThreadPanel>, cx: &mut Driver) {
    let bounds = pane.read_with(cx, |pane, _| pane.bounds());
    let card = cx.bounds("composer-card").expect("a composer");
    cx.click_at(
        fuju::Point::new(bounds.center().x, card.top() + 24.),
        fuju::Modifiers::default(),
    );
    draw(cx);
}

fn turns_sent(host: &MountedShell) -> Vec<(String, String)> {
    sent(host)
        .into_iter()
        .filter_map(|payload| match payload {
            ClientPayload::Command(Command::SendTurn {
                session_id, text, ..
            }) => Some((session_id, text)),
            _ => None,
        })
        .collect()
}

fn typed_reaches(host: &MountedShell, cx: &mut Driver) -> Vec<String> {
    const TYPED: &str = "typed line";
    let _ = sent(host);
    cx.type_text(TYPED);
    cx.keys("enter");
    draw(cx);
    turns_sent(host)
        .into_iter()
        .map(|(thread, text)| {
            assert_eq!(text, TYPED, "the line alone is sent");
            thread
        })
        .collect()
}

fn threads_in_a_project(hosts: &HashMap<HostKey, WorkspaceHost>, cx: &mut Driver) {
    let project = tcode_core::project::Project::from_root(PANES_CWD.into());
    let (topic, ServerEvent::IndexSnapshot(mut index)) = panes_index(&[]) else {
        unreachable!("an index");
    };
    for meta in &mut index.sessions {
        meta.project_id = Some(project.id.clone());
    }
    index.projects = vec![project];
    for host in hosts.values() {
        host.host
            .send([(topic.clone(), ServerEvent::IndexSnapshot(index.clone()))]);
        draw(cx);
        heard(host, cx);
    }
}

fn search_palette(shell: &Model<AppShell>, query: &str, cx: &mut Driver) {
    open_command_palette(shell, cx);
    settle(cx);
    cx.type_text(query);
    draw(cx);
}

fn bounds(selector: &'static str, cx: &mut Driver) -> fuju::Rect {
    cx.bounds(selector)
        .unwrap_or_else(|| panic!("no {selector}"))
}

fn bound(selector: &'static str, cx: &mut Driver) -> bool {
    cx.bounds(selector).is_some()
}

fn click(selector: &'static str, cx: &mut Driver) {
    tap(bounds(selector, cx).center(), cx);
}

fn click_settle(selector: &'static str, cx: &mut Driver) {
    tap_settle(bounds(selector, cx).center(), cx);
}

fn click_point(position: fuju::Point, cx: &mut Driver) {
    let none = fuju::Modifiers::default();
    cx.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::MouseDown(crate::scene::Pointer {
                button: PointerButton::Primary,
                position,
                modifiers: none,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseUp(crate::scene::Pointer {
                button: PointerButton::Primary,
                position,
                modifiers: none,
                click_count: 1,
            }),
            cx,
        );
    });
}

fn reduce_motion(cx: &mut TestPage) {
    cx.update(|cx| cx.set_reduce_motion(true));
}

fn ws_upd<R>(
    shell: &Model<AppShell>,
    cx: &mut Driver,
    f: impl FnOnce(&mut WindowState, &mut ModelCx<WindowState>) -> R,
) -> R {
    shell.read_with(cx, |s, _| s.window_state()).update(cx, f)
}

fn ws_read<R>(
    shell: &Model<AppShell>,
    cx: &Driver,
    f: impl FnOnce(&WindowState, &ClientUi) -> R,
) -> R {
    shell.read_with(cx, |s, cx| f(s.window_state.read(cx), cx))
}

fn history(shell: &Model<AppShell>, cx: &Driver) -> Vec<Destination> {
    ws_read(shell, cx, |s, _| s.history().to_vec())
}

fn dest(shell: &Model<AppShell>, cx: &Driver) -> Destination {
    shell.read_with(cx, |s, cx| s.destination(cx))
}

fn route(shell: &Model<AppShell>, cx: &Driver) -> Route {
    ws_read(shell, cx, |s, _| s.route())
}

fn page_id(shell: &Model<AppShell>, cx: &Driver) -> Option<String> {
    shell.read_with(cx, |s, cx| s.page_thread(cx).map(|t| t.session_id))
}

fn store_show(store: &Model<WorkspaceStore>, id: &str, cx: &mut Driver) {
    store.update(cx, |s, cx| s.show_thread(id.into(), cx));
}

fn show(shell: &Model<AppShell>, id: &str, cx: &mut Driver) {
    store_show(&store_of(shell, cx), id, cx);
}

fn toggle_panel(store: &Model<WorkspaceStore>, id: &str, tab: RightTab, cx: &mut Driver) {
    store.update(cx, |s, cx| s.toggle_tab_panel_for(id, tab, cx));
    settle(cx);
}

fn heard(host: &WorkspaceHost, cx: &mut Driver) {
    cx.flush();
    draw(cx);
    let _ = sent(&host.host);
}

fn drafts_asked(host: &WorkspaceHost) -> Vec<Option<String>> {
    sent(&host.host)
        .into_iter()
        .filter_map(|payload| match payload {
            ClientPayload::Command(Command::StartDraft { project_id, .. }) => {
                Some(Some(project_id))
            }
            ClientPayload::Command(Command::StartScratchDraft) => Some(None),
            _ => None,
        })
        .collect()
}

fn ack_draft_matching(host: &MountedShell, draft: &str, matches: impl Fn(&ClientPayload) -> bool) {
    let request = std::iter::from_fn(|| host.outgoing.try_recv().ok())
        .map(|line| decode_client_line(&line).expect("client line"))
        .find(|message| matches(&message.payload))
        .expect("a draft was asked for");
    push_ack(
        &host.incoming,
        request.id,
        Ok(tcode_protocol::CommandResponse::SessionId(Some(
            draft.into(),
        ))),
    );
}

fn await_restore_update(
    shell: &Model<AppShell>,
    cx: &mut Driver,
    ready: impl Fn(&WorkspaceStore, &ClientUi) -> bool,
) {
    let store = store_of(shell, cx);
    for _ in 0..500 {
        cx.flush();
        draw(cx);
        if store.read_with(cx, |store, cx| ready(store, cx)) {
            return;
        }
    }
    panic!("restore host update never arrived");
}

fn restore_index(shell: &Model<AppShell>, host: &MountedShell, present: bool, cx: &mut Driver) {
    host.drain_observed();
    let scope_request = host
        .observed
        .borrow()
        .iter()
        .rev()
        .find_map(|message| {
            matches!(
                message.payload,
                ClientPayload::Subscribe(tcode_protocol::Subscription {
                    topic: Topic::Scope,
                    ..
                })
            )
            .then_some(message.id)
        })
        .expect("Scope subscription");
    crate::store::tests::seed_full_scope_reply(
        &store_of(shell, cx),
        &host.incoming,
        scope_request,
        Vec::new(),
        cx,
    );
    let sessions = present
        .then(|| codex_meta("/project", "thread-a", 0))
        .into_iter()
        .collect();
    push_event(
        &host.incoming,
        Topic::Index,
        ev_index(sessions, Vec::new()).1,
    );
    await_restore_update(shell, cx, |store, _| store.index_hydrated());
}

fn restore_status(shell: &Model<AppShell>, host: &MountedShell, cx: &mut Driver) {
    host.send([ev_status(session_status(
        "thread-a",
        std::path::Path::new("/project"),
    ))]);
    await_restore_update(shell, cx, |store, cx| {
        store
            .chat_active_session_for(Some("thread-a"), cx)
            .is_some()
    });
}

fn deliver_thread(
    shell: &Model<AppShell>,
    host: &MountedShell,
    session: &str,
    subagent: bool,
    cx: &mut Driver,
) {
    let mut meta = meta_for(
        agent::ProviderKind::Codex,
        "/project",
        Some("child-model"),
        session,
        0,
    );
    meta.native_subagent = subagent.then(|| "spawn-1".into());
    let mut status = session_status(session, std::path::Path::new("/project"));
    status.requested_model = meta.model.clone();
    status.activity.turn_running = subagent;
    status.conversation_read_only = subagent;
    status
        .provider_option_descriptors
        .push(agent::OptionDescriptor::Select {
            id: "reasoningEffort".into(),
            label: "Reasoning effort".into(),
            options: vec![agent::SelectOption {
                value: "high".into(),
                label: "High".into(),
                description: None,
                unavailable: None,
                speed: None,
                summary: None,
                approval: None,
                apply: None,
            }],
            default_value: None,
            role: agent::OptionRole::Effort,
            apply: Default::default(),
            minimum: None,
            recommended: None,
            permissive: None,
        });
    status.provider_option_selections = vec![agent::OptionSelection {
        id: "reasoningEffort".into(),
        value: serde_json::json!("high"),
    }];
    show(shell, session, cx);
    host.send([
        ev_settings(Default::default()),
        (
            Topic::Index,
            ServerEvent::IndexUpsertSession(Box::new(meta)),
        ),
        ev_status(status),
        ev_plan(session),
        ev_snap(session, 0, Vec::new()),
    ]);
    await_restore_update(shell, cx, |store, cx| {
        !store.chat_loading_for(Some(session), cx) && store.timeline_settled_for(session)
    });
}

use crate::test_frames::{draw, draw_settled as settle};

fn snapshot(turns: u64, records: Vec<tcode_core::session::StoredEvent>) -> ServerEvent {
    tcode_protocol::test_support::session_snapshot(records, turns)
}

fn mount_panes(cx: &mut TestPage) -> (Model<AppShell>, MountedShell, &mut Driver) {
    mount_panes_with(cx, None)
}

fn mount_panes_with(
    cx: &mut TestPage,
    client_host: Option<Rc<dyn ClientHost>>,
) -> (Model<AppShell>, MountedShell, &mut Driver) {
    let (shell, host, cx) = mount_with(cx, client_host);
    cx.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.activate_window();
        crate::shortcut::init(cx);
    });
    resize(cx, 2000.);
    host.send([ev_settings(Default::default()), panes_index(&[])]);
    serve_thread(&host, "thread-1");
    show(&shell, "thread-1", cx);
    await_loaded(&shell, "thread-1", cx);
    settle(cx);
    (shell, host, cx)
}

const PANES_CWD: &str = "/tmp/tcode-panes";

fn serve_and_load(shell: &Model<AppShell>, host: &MountedShell, id: &str, cx: &mut Driver) {
    serve_thread(host, id);
    await_loaded(shell, id, cx);
    settle(cx);
}

fn open_agent_in(
    store: &Model<WorkspaceStore>,
    agent: &str,
    chat: Option<Model<crate::chat::ChatView>>,
    cx: &mut Driver,
) {
    cx.update(|window, cx| {
        crate::agents_panel::open_agent(store, agent.into(), chat, None, window, cx)
    });
    draw(cx);
}

fn panes_index(archived: &[&str]) -> (Topic, ServerEvent) {
    let sessions = [("thread-1", 2), ("thread-2", 1)].map(|(id, updated_at)| {
        let mut meta = codex_meta(PANES_CWD, id, updated_at);
        meta.archived_at = archived.contains(&id).then_some(3);
        meta
    });
    ev_index(sessions.to_vec(), Vec::new())
}

fn serve_mention_composer(host: &MountedShell, id: &str, draft: bool) {
    let mut status = session_status(id, std::path::Path::new(PANES_CWD));
    status.draft = draft;
    status.control = Some(tcode_protocol::ControlStatus {
        self_settle: None,
        tools_offered: true,
    });
    host.send([ev_status(status)]);
}

fn serve_status(host: &MountedShell, id: &str, draft: bool) {
    let mut status = session_status(id, std::path::Path::new(PANES_CWD));
    status.draft = draft;
    host.send([ev_status(status)]);
}

#[cfg(preview_backend)]
fn render_preview_here(host: &MountedShell, id: &str, cx: &mut Driver) {
    host.drain_observed();
    let client = host
        .observed
        .borrow()
        .iter()
        .rev()
        .find_map(|message| match &message.payload {
            ClientPayload::Subscribe(tcode_protocol::Subscription {
                topic: Topic::Preview { client },
                ..
            }) => Some(client.clone()),
            _ => None,
        })
        .expect("the client offers to render previews");
    let session = tcode_protocol::PreviewSession {
        session_id: id.into(),
        renderer: Some(client.clone()),
        ..Default::default()
    };
    host.send([
        (
            Topic::PreviewSession {
                session_id: id.into(),
            },
            ServerEvent::PreviewSessionReplaced(session.clone()),
        ),
        (
            Topic::Preview { client },
            ServerEvent::PreviewRenderingReplaced(vec![session]),
        ),
    ]);
    cx.flush();
    cx.flush();
}

fn serve_thread(host: &MountedShell, id: &str) {
    serve_status(host, id, false);
    host.send([ev_snap(id, 0, Vec::new())]);
}

fn pane_threads(shell: &Model<AppShell>, cx: &Driver) -> Vec<Option<String>> {
    shell.read_with(cx, |shell, cx| {
        shell
            .column
            .as_ref()
            .expect("attached")
            .all_panes(cx)
            .iter()
            .map(|pane| pane.read(cx).session_id().map(str::to_owned))
            .collect()
    })
}

fn keyboard_pane(shell: &Model<AppShell>, cx: &mut Driver) -> Option<usize> {
    cx.update(|window, cx| {
        shell
            .read(cx)
            .column
            .as_ref()
            .expect("attached")
            .all_panes(cx)
            .iter()
            .position(|pane| pane.focus_handle(cx).contains_focused(window, cx))
    })
}

fn pane_bounds(shell: &Model<AppShell>, cx: &Driver) -> Vec<fuju::Rect> {
    shell.read_with(cx, |shell, cx| {
        let attachment = shell.column.as_ref().expect("attached");
        attachment
            .all_panes(cx)
            .iter()
            .map(|pane| pane.read(cx).bounds())
            .collect()
    })
}

fn answer_draft(shell: &Model<AppShell>, host: &MountedShell, draft: &str, cx: &mut Driver) {
    ack_draft(host, draft);
    await_restore_update(shell, cx, |store, _| store.is_thread_open(draft));
    serve_and_load(shell, host, draft, cx);
}

fn ack_draft(host: &MountedShell, draft: &str) {
    ack_draft_matching(host, draft, |payload| {
        matches!(payload, ClientPayload::Command(Command::StartScratchDraft))
    });
}

fn open_beside_from_list(
    shell: &Model<AppShell>,
    host: &MountedShell,
    row: &'static str,
    id: &str,
    cx: &mut Driver,
) {
    let row = cx.bounds(row).expect("the thread's row");
    let alt = fuju::Modifiers {
        alt: true,
        ..Default::default()
    };
    cx.move_to(row.center(), alt);
    draw(cx);
    cx.click_at(row.center(), alt);
    draw(cx);
    serve_thread(host, id);
    await_restore_update(shell, cx, |store, cx| !store.chat_loading_for(Some(id), cx));
    crate::test_frames::draw_settled(cx);
}

fn drag_point(from: fuju::Point, to: fuju::Point, release: bool, cx: &mut Driver) {
    let none = fuju::Modifiers::default();
    cx.move_to(from, none);
    draw(cx);
    cx.press(from, PointerButton::Primary, none);
    draw(cx);
    for step in [from + fuju::Point::new(20., 0.), (from + to) / 2., to] {
        cx.move_to(step, none);
        draw(cx);
    }
    if release {
        cx.release(to, PointerButton::Primary, none);
        draw(cx);
    } else {
        settle(cx);
    }
}

fn drag_row(row: &'static str, to: fuju::Point, cx: &mut Driver) {
    drag_point(bounds(row, cx).center(), to, false, cx);
}

fn only_pane(shell: &Model<AppShell>, cx: &Driver) -> fuju::Rect {
    shell.read_with(cx, |shell, cx| {
        let panes = shell.column.as_ref().expect("attached").all_panes(cx);
        assert_eq!(panes.len(), 1);
        panes[0].read(cx).bounds()
    })
}

fn serve_spawning(host: &MountedShell, id: &str, spawns: &[&str]) {
    let mut events = vec![
        turn_start(&format!("{id}-turn")),
        user_done(&format!("{id}-ask"), "Look around"),
    ];
    events.extend(
        spawns
            .iter()
            .map(|s| subagent_started(s, &format!("Survey for {s}"))),
    );
    serve_status(host, id, false);
    host.send([ev_snap(id, 1, events)]);
}

fn mount_lead_with_agent(cx: &mut TestPage) -> (Model<AppShell>, MountedShell, &mut Driver) {
    let (shell, host, cx) = mount_panes(cx);
    host.send([lead_with_agent_index("thread-1")]);
    await_restore_update(&shell, cx, |store, _| {
        store.thread_meta("agent-1").is_some()
    });
    draw(cx);
    (shell, host, cx)
}

fn lead_with_agent_index(lead_title: &str) -> (Topic, ServerEvent) {
    let (topic, ServerEvent::IndexSnapshot(mut index)) = panes_index(&[]) else {
        unreachable!("panes_index sends a snapshot");
    };
    index.sessions[0].title = lead_title.into();
    let mut agent = index.sessions[1].clone();
    agent.id = "agent-1".into();
    agent.title = "agent-1".into();
    agent.parent_session_id = Some("thread-1".into());
    agent.created_at = 3;
    index.sessions.push(agent);
    (topic, ServerEvent::IndexSnapshot(index))
}

fn serve_changed_turn(host: &MountedShell, id: &str, file: &str) {
    let turn_id = format!("turn-{file}");
    let diff = format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n-fn old() {{}}\n+fn new() {{}}\n"
    );
    let events = [
        turn_start(&turn_id),
        agent::AgentEvent::TurnChangesUpdated {
            turn_id: turn_id.clone(),
            changes: agent::file_changes_from_unified_diff(&diff).changes,
            completeness: agent::ChangeCompleteness::Exact,
        },
        turn_done(&turn_id),
    ];
    host.send(events.into_iter().map(|e| ev_agent(id, e)));
}

fn open_agent_from_panel(shell: &Model<AppShell>, host: &MountedShell, cx: &mut Driver) {
    click("agent-row-agent-1", cx);
    serve_thread(host, "agent-1");
    await_restore_update(shell, cx, |store, cx| {
        !store.chat_loading_for(Some("agent-1"), cx) && store.timeline_settled_for("agent-1")
    });
    settle(cx);
}

fn choose_from_palette(shell: &Model<AppShell>, label: &str, cx: &mut Driver) {
    open_command_palette(shell, cx);
    draw(cx);
    cx.type_text(&format!(">{label}"));
    draw(cx);
    keys("enter", cx);
    draw(cx);
}

fn side_by_side(shell: &Model<AppShell>, serve: impl FnOnce(), cx: &mut Driver) {
    let row = cx
        .bounds("sidebar-thread-thread-2")
        .expect("the thread's row");
    let alt = fuju::Modifiers {
        alt: true,
        ..Default::default()
    };
    cx.move_to(row.center(), alt);
    draw(cx);
    cx.click_at(row.center(), alt);
    settle(cx);
    serve();
    await_loaded(shell, "thread-2", cx);
    settle(cx);
    keys("secondary-alt-left", cx);
    settle(cx);
    assert_eq!(
        pane_threads(shell, cx),
        [Some("thread-1".into()), Some("thread-2".into())]
    );
    assert_eq!(keyboard_pane(shell, cx), Some(0));
}

fn press_with_a_frame_between(at: fuju::Point, cx: &mut Driver) {
    cx.move_to(at, fuju::Modifiers::default());
    draw(cx);
    cx.press(at, PointerButton::Primary, fuju::Modifiers::default());
    draw(cx);
    cx.release(at, PointerButton::Primary, fuju::Modifiers::default());
    crate::test_frames::draw_settled(cx);
}

fn panel_of(store: &Model<WorkspaceStore>, session_id: &str, cx: &Driver) -> Option<RightTab> {
    store.read_with(cx, |store, _| {
        let panel = store.panel_state_for(Some(session_id));
        panel.right_panel_open.then_some(panel.right_tab)
    })
}

fn press_only(at: fuju::Point, cx: &mut Driver) {
    let none = fuju::Modifiers::default();
    cx.press(at, PointerButton::Primary, none);
    draw(cx);
    cx.release(fuju::Point::new(1., 1.), PointerButton::Primary, none);
    draw(cx);
}

struct LocalShellHost {
    shell: Model<AppShell>,
    store: Model<WorkspaceStore>,
    host: tcode_runtime::pipe::SpawnedHost,
    driver: crate::store::tests::LocalHostDriver,
    root: std::path::PathBuf,
}

impl LocalShellHost {
    fn shutdown(mut self, cx: &mut Driver) {
        self.driver.shutdown(cx, &self.host);
        drop(self.shell);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn mount_local_host<'a>(
    name: &str,
    cx: &'a mut TestPage,
    client: Option<Rc<dyn ClientHost>>,
    seed: impl FnOnce(&std::path::Path, &tcode_services::store::SessionStore),
) -> (LocalShellHost, &'a mut Driver) {
    let root = crate::store::tests::scratch_root(name);
    let disk = tcode_services::store::SessionStore::open_at(root.clone()).expect("open test store");
    seed(&root, &disk);
    let (shell, store, host, driver, cx) = mount_on_host(cx, disk, client);
    (
        LocalShellHost {
            shell,
            store,
            host,
            driver,
            root,
        },
        cx,
    )
}

fn mount_on_host(
    cx: &mut TestPage,
    disk: tcode_services::store::SessionStore,
    client: Option<Rc<dyn ClientHost>>,
) -> (
    Model<AppShell>,
    Model<WorkspaceStore>,
    tcode_runtime::pipe::SpawnedHost,
    crate::store::tests::LocalHostDriver,
    &mut Driver,
) {
    let host = tcode_runtime::pipe::spawn_host(disk, tcode_runtime::pipe::HostServices::default())
        .expect("spawn test host");
    let driver = crate::store::tests::LocalHostDriver::new(&host);
    let (shell, _transport, cx) = mount_with(cx, client.clone());
    let store = store_of(&shell, cx);
    store.update(cx, |store, cx| {
        *store = WorkspaceStore::new_attached(
            driver.link.clone(),
            crate::store::WorkspaceAttachment::Local,
            client,
            None,
            cx,
        );
    });
    (shell, store, host, driver, cx)
}

pub(crate) fn shell_behind(store: &Model<WorkspaceStore>, cx: &mut TestPage) {
    let (shell, host, cx) = mount(cx);
    let own = store_of(&shell, cx);
    cx.update(|_, cx| {
        cx.subscribe(store, move |_, shown: &ShowThread, cx| {
            let _ = &host;
            own.update(cx, |own, cx| own.show_thread(shown.session_id.clone(), cx));
        })
        .detach();
    });
}

fn mount(cx: &mut TestPage) -> (Model<AppShell>, MountedShell, &mut Driver) {
    mount_with(cx, None)
}

fn mount_with(
    cx: &mut TestPage,
    client_host: Option<Rc<dyn ClientHost>>,
) -> (Model<AppShell>, MountedShell, &mut Driver) {
    cx.update(crate::test_client::init);
    if let Some(client) = client_host {
        cx.update(|cx| crate::test_client::attach(client, true, cx));
    }
    let (transport, shell_host) = MountedShell::pair();
    let transport = RefCell::new(Some(transport));
    let (shell, cx) = open_shell_window(None, cx, |window, cx| {
        let window_state = cx.model(|_| WindowState::default());
        AppShell::new(
            window_state,
            ShellSetup {
                local: Some(Rc::new(move |_| {
                    Ok(transport.borrow_mut().take().expect("one attachment"))
                })),
                ..Default::default()
            },
            window,
            cx,
        )
    });
    if let Some(store) = shell.read_with(cx, |shell, cx| shell.store(cx)) {
        crate::store::tests::seed_full_scope(&store, &shell_host.incoming, Vec::new(), cx);
    }
    (shell, shell_host, cx)
}

fn locale() -> crate::settings::TestLocaleGuard {
    crate::settings::TestLocaleGuard::acquire()
}

fn remote(id: &str) -> HostKey {
    HostKey::Remote(id.into())
}

fn tap(at: fuju::Point, cx: &mut Driver) {
    cx.click_at(at, fuju::Modifiers::default());
    draw(cx);
}

fn tap_settle(at: fuju::Point, cx: &mut Driver) {
    cx.click_at(at, fuju::Modifiers::default());
    settle(cx);
}

fn keys(seq: &str, cx: &mut Driver) {
    cx.keys(seq);
}

fn await_loaded(shell: &Model<AppShell>, id: &str, cx: &mut Driver) {
    await_restore_update(shell, cx, |store, cx| !store.chat_loading_for(Some(id), cx));
}

fn open_command_palette(shell: &Model<AppShell>, cx: &mut Driver) {
    shell
        .read_with(cx, |shell, _| shell.window_state())
        .update(cx, |state, cx| state.open_palette(cx));
}

fn meta_for(
    provider: agent::ProviderKind,
    cwd: &str,
    model: Option<&str>,
    id: &str,
    updated_at: u64,
) -> tcode_core::project::SessionMeta {
    let mut meta =
        tcode_core::project::SessionMeta::new(provider, cwd.into(), model.map(Into::into));
    meta.id = id.into();
    meta.title = id.into();
    meta.updated_at = updated_at;
    meta
}

fn codex_meta(cwd: &str, id: &str, updated_at: u64) -> tcode_core::project::SessionMeta {
    meta_for(agent::ProviderKind::Codex, cwd, None, id, updated_at)
}

fn project(id: &str, name: &str, root: &str, created_at: u64) -> tcode_core::project::Project {
    tcode_core::project::Project {
        name: name.into(),
        created_at,
        ..crate::test_client::project_at(id, std::path::Path::new(root))
    }
}

fn ev_settings(s: tcode_core::settings::Settings) -> (Topic, ServerEvent) {
    (Topic::Settings, ServerEvent::SettingsSnapshot(s))
}

fn ev_index(
    sessions: Vec<tcode_core::project::SessionMeta>,
    projects: Vec<tcode_core::project::Project>,
) -> (Topic, ServerEvent) {
    (
        Topic::Index,
        tcode_protocol::test_support::index_snapshot(projects, sessions),
    )
}

fn ev_status(status: tcode_protocol::SessionStatus) -> (Topic, ServerEvent) {
    (
        tcode_protocol::test_support::status_topic(&status.session_id),
        ServerEvent::SessionStatusReplaced(Box::new(status)),
    )
}

fn ev_plan(id: &str) -> (Topic, ServerEvent) {
    (
        Topic::SessionPlan {
            session_id: id.into(),
        },
        ServerEvent::SessionPlanReplaced(tcode_protocol::SessionPlan {
            session_id: id.into(),
            steps: Vec::new(),
            explanation: None,
        }),
    )
}

fn ev_snap(id: &str, turns: u64, events: Vec<agent::AgentEvent>) -> (Topic, ServerEvent) {
    (
        Topic::SessionEvents {
            session_id: id.into(),
        },
        snapshot(turns, events.into_iter().map(Into::into).collect()),
    )
}

fn ev_agent(id: &str, event: agent::AgentEvent) -> (Topic, ServerEvent) {
    (
        Topic::SessionEvents {
            session_id: id.into(),
        },
        ServerEvent::SessionEvent(event.into()),
    )
}

use agent::test_support::ev::{assistant as msg_done, turn_done, turn_started as turn_start};

fn item(id: &str, content: agent::ItemContent) -> agent::ThreadItem {
    agent::ThreadItem {
        id: id.into(),
        parent_item_id: None,
        content,
    }
}

fn user_done(id: &str, text: &str) -> agent::AgentEvent {
    agent::test_support::ev::completed(agent::test_support::item::user(id, text))
}

fn subagent_started(id: &str, description: &str) -> agent::AgentEvent {
    agent::test_support::ev::started(agent::test_support::item::subagent(
        id,
        None,
        "explore",
        description,
        agent::ItemStatus::InProgress,
    ))
}

fn pr_link(number: u64) -> tcode_core::pull_request::ThreadPullRequestLink {
    tcode_core::pull_request::ThreadPullRequestLink::new(
        tcode_core::pull_request::PullRequestKey {
            host: "github.com".into(),
            repository: "acme/api".into(),
            number,
        },
        format!("https://github.com/acme/api/pull/{number}"),
        tcode_core::pull_request::PullRequestSource::Manual,
        None,
    )
}

fn resize(cx: &mut Driver, width: f32) {
    crate::test_frames::resize(cx, width, 800.);
}

fn as_mobile(cx: &mut TestPage) {
    cx.update(crate::window_seam::force_mobile_layout);
}

fn touch_drag(cx: &mut Driver, id: u64, steps: &[(fuju::Touch, f32, f32, u64)]) {
    for &(phase, x, y, elapsed) in steps {
        cx.advance(Duration::from_millis(elapsed));
        crate::test_frames::touch(cx, id, phase, fuju::Point::new(x, y));
    }
}

fn sent(host: &MountedShell) -> Vec<ClientPayload> {
    let mut payloads: Vec<_> = host
        .observed
        .borrow_mut()
        .drain(..)
        .map(|message| message.payload)
        .collect();
    while let Ok(line) = host.outgoing.try_recv() {
        payloads.push(decode_client_line(&line).expect("client line").payload);
    }
    payloads
}

fn store_of(shell: &Model<AppShell>, cx: &Driver) -> Model<WorkspaceStore> {
    shell.read_with(cx, |shell, cx| shell.store(cx).expect("attached"))
}

use crate::test_client::session_status;

fn seed_wide_diff(shell: &Model<AppShell>, host: &MountedShell, cx: &mut Driver) {
    seed_wide_diff_with(shell, host, cx, Vec::new());
}

fn seed_wide_diff_with(
    shell: &Model<AppShell>,
    host: &MountedShell,
    cx: &mut Driver,
    extra: Vec<agent::AgentEvent>,
) {
    let session = "thread-1";
    let cwd = std::path::Path::new("/tmp/tcode-compact-panel");
    let path = "a/deeply/nested/module/tree/with/an/absurdly/long/file_name.rs";
    let long = "x".repeat(400);
    let diff = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n\
             @@ -1 +1 @@\n-fn old() {{}}\n+fn new_{long}() {{}}\n"
    );
    host.send([
        (
            Topic::SessionStatus {
                session_id: session.into(),
            },
            ServerEvent::SessionStatusReplaced(Box::new(session_status(session, cwd))),
        ),
        (
            Topic::SessionEvents {
                session_id: session.into(),
            },
            snapshot(
                0,
                [
                    agent::AgentEvent::TurnStarted {
                        turn_id: "turn-1".into(),
                    },
                    agent::AgentEvent::TurnChangesUpdated {
                        turn_id: "turn-1".into(),
                        changes: agent::file_changes_from_unified_diff(&diff).changes,
                        completeness: agent::ChangeCompleteness::Exact,
                    },
                ]
                .into_iter()
                .chain(extra)
                .map(Into::into)
                .collect(),
            ),
        ),
    ]);
    let store = store_of(shell, cx);
    store.update(cx, |store, cx| store.show_thread(session.into(), cx));
    cx.flush();
    cx.flush();
}

fn drain_git_queries(
    host: &MountedShell,
    git_diff: Option<&tcode_protocol::GitDiffResult>,
) -> Vec<u64> {
    let mut held = Vec::new();
    while let Ok(line) = host.outgoing.try_recv() {
        let line = decode_client_line(&line).expect("client line");
        let ClientPayload::Query(query) = line.payload else {
            continue;
        };
        let result = match (&query, git_diff) {
            (tcode_protocol::Query::LoadGitDiff { .. }, Some(diff)) => {
                held.push(line.id);
                Ok(tcode_protocol::QueryResponse::GitDiff(diff.clone()))
            }
            (tcode_protocol::Query::LoadGitDiff { .. }, None) => {
                held.push(line.id);
                continue;
            }
            _ => Err(tcode_protocol::ProtocolError::new(
                "not_found",
                "no checkout in this test",
            )),
        };
        answer_query(host, line.id, result);
    }
    held
}

fn draw_until(
    cx: &mut Driver,
    host: &MountedShell,
    selector: &'static str,
    git_diff: Option<&tcode_protocol::GitDiffResult>,
) -> usize {
    let mut git_diff_reads = 0;
    for _ in 0..12 {
        cx.flush();
        git_diff_reads +=
            drain_git_queries(host, Some(git_diff.unwrap_or(&Default::default()))).len();
        cx.advance(std::time::Duration::from_millis(100));
        draw(cx);
        if cx.bounds(selector).is_some() {
            return git_diff_reads;
        }
    }
    panic!("{selector} never laid out");
}

fn mount_crowded_thread(cx: &mut TestPage) -> (Model<AppShell>, MountedShell, &mut Driver) {
    cx.update(|cx| cx.set_reduce_motion(true));
    mount_thread_with(cx, ten_agents(agent::ItemStatus::InProgress))
}

fn ten_agents(status: agent::ItemStatus) -> Vec<agent::AgentEvent> {
    (0..10)
        .map(|i| {
            let mut ev = subagent_started(&format!("agent-{i}"), &format!("Survey module {i}"));
            if let agent::AgentEvent::ItemStarted(ref mut item) = ev
                && let agent::ItemContent::Subagent { status: s, .. } = &mut item.content
            {
                *s = status;
            }
            ev
        })
        .collect()
}

fn mount_thread_with(
    cx: &mut TestPage,
    events: Vec<agent::AgentEvent>,
) -> (Model<AppShell>, MountedShell, &mut Driver) {
    let (shell, host, cx) = mount(cx);
    let mut parent = meta_for(
        agent::ProviderKind::ClaudeCode,
        "/tmp/tcode-compact-panel",
        None,
        "thread-0",
        0,
    );
    parent.title = "Plan the checkout service retry and timeout policy".into();
    let mut meta = meta_for(
        agent::ProviderKind::ClaudeCode,
        "/tmp/tcode-compact-panel",
        None,
        "thread-1",
        0,
    );
    meta.parent_session_id = Some(parent.id.clone());
    meta.pull_requests = (1..=10).map(pr_link).collect();
    let git = tcode_core::git::GitStatus {
        is_repo: true,
        has_commits: true,
        has_upstream: true,
        has_working_tree_changes: true,
        ..Default::default()
    };
    host.send([
        ev_settings(Default::default()),
        ev_index(vec![parent, meta], Vec::new()),
        (
            Topic::GitStatus {
                session_id: "thread-1".into(),
            },
            ServerEvent::GitStatusReplaced(tcode_protocol::GitStatusStatus {
                status: Some(git),
                error: None,
                busy: false,
            }),
        ),
    ]);
    seed_wide_diff_with(&shell, &host, cx, events);
    (shell, host, cx)
}

fn top_row(cx: &mut Driver) -> Option<usize> {
    let top = cx.bounds("chat-timeline")?.top();
    (0..1_000).find(|row| {
        cx.bounds(format!("timeline-row-{row}").leak())
            .is_some_and(|bounds| bounds.bottom() > top)
    })
}

fn open_working_tree_panel(shell: &Model<AppShell>, host: &MountedShell, cx: &mut Driver) {
    let session = "thread-1";
    let cwd = std::path::Path::new("/tmp/tcode-working-tree");
    host.send([
        (
            Topic::SessionStatus {
                session_id: session.into(),
            },
            ServerEvent::SessionStatusReplaced(Box::new(session_status(session, cwd))),
        ),
        (
            Topic::SessionEvents {
                session_id: session.into(),
            },
            snapshot(
                0,
                vec![
                    agent::AgentEvent::TurnStarted {
                        turn_id: "turn-1".into(),
                    }
                    .into(),
                ],
            ),
        ),
    ]);
    let store = store_of(shell, cx);
    store.update(cx, |store, cx| store.show_thread(session.into(), cx));
    cx.flush();
    resize(cx, 1200.);
    store.update(cx, |store, cx| {
        store.toggle_tab_panel_for(session, tcode_core::ui::RightTab::Diff, cx)
    });
}

fn held_git_diff_read(host: &MountedShell, cx: &mut Driver) -> u64 {
    settle(cx);
    let reads = drain_git_queries(host, None);
    let [id] = reads.as_slice() else {
        panic!("expected one working tree read, got {reads:?}");
    };
    *id
}

fn answer_query(
    host: &MountedShell,
    id: u64,
    result: Result<tcode_protocol::QueryResponse, tcode_protocol::ProtocolError>,
) {
    push_query(&host.incoming, id, result);
}

fn answer_git_diff(host: &MountedShell, id: u64, diff: &tcode_protocol::GitDiffResult) {
    answer_query(
        host,
        id,
        Ok(tcode_protocol::QueryResponse::GitDiff(diff.clone())),
    );
}

fn created_files(files: &[(&str, u32)]) -> tcode_protocol::GitDiffResult {
    let (changes, texts) = files
        .iter()
        .map(|&(path, lines)| {
            let text = (1..=lines).map(|line| format!("{path} line {line}\n"));
            let patch = format!(
                "@@ -0,0 +1,{lines} @@\n{}",
                text.clone()
                    .map(|line| format!("+{line}"))
                    .collect::<String>()
            );
            (
                agent::FileChange {
                    path: path.into(),
                    kind: agent::FileChangeKind::Create,
                    diff: Some(patch),
                },
                tcode_protocol::GitFileText {
                    old: None,
                    new: Some(text.collect()),
                },
            )
        })
        .unzip();
    tcode_protocol::GitDiffResult {
        changes,
        texts,
        ..Default::default()
    }
}

fn complete_turn(host: &MountedShell) {
    host.send([ev_agent("thread-1", turn_done("turn-1"))]);
}

fn serve_log(
    host: &MountedShell,
    status: tcode_protocol::SessionStatus,
    events: Vec<agent::AgentEvent>,
) {
    let id = status.session_id.clone();
    host.send([
        ev_status(status),
        (
            Topic::SessionEvents { session_id: id },
            snapshot(1, events.into_iter().map(Into::into).collect()),
        ),
    ]);
}

fn serve_running_command(host: &MountedShell) {
    let mut status = session_status("thread-1", std::path::Path::new(PANES_CWD));
    status.activity.working = true;
    status.activity.turn_running = true;
    status.running_turn = Some(tcode_core::session::RunningTurn {
        turn: 0,
        started_at: None,
    });
    serve_log(
        host,
        status,
        vec![
            turn_start("turn"),
            user_done("user", "Look at the build."),
            msg_done("reply", "I will build it first."),
            agent::AgentEvent::ItemStarted(item(
                "cmd",
                agent::ItemContent::CommandExecution {
                    command: "cargo build".into(),
                    input: Vec::new(),
                    output: "line 0\nline 1\n".into(),
                    exit_code: None,
                    status: agent::ItemStatus::InProgress,
                },
            )),
        ],
    );
}

mod drafts;
mod hosts;
mod keyboard;
mod launch;
mod machines;
mod navigation;
mod panes;
mod right_panel;

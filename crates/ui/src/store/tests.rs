use crate::session::{ClientUi, Model};
use crate::test_frames::Driver;
use agent::{
    AgentEvent, ItemContent, ProviderKind, TurnStatus,
    test_support::{ev, item},
};
use tcode_core::{
    project::{Project, SessionMeta},
    session::{EntryContent, ReviewComment, ReviewSide, StoredEvent},
    settings::Settings,
    test_support::stored,
};
use tcode_protocol::{
    Command, EventEnvelope, ServerEvent, Subscription, Topic,
    test_support::{envelope, index_snapshot},
};
use tcode_runtime::pipe::{HostServices, spawn_host};
use tcode_services::store::SessionStore;

use super::{WorkspaceAttachment, WorkspaceStore, history::HeldHistory};

pub(crate) use crate::test_client::{
    LiveHost, LocalHostDriver, ScratchDir, ScriptedHost, answer_outside_index, archived,
    attach_mux as attach, draft_status, host_index, hosting_state, place_shown_threads, project_at,
    scratch_root, seed_full_scope, seed_full_scope_reply, seed_scope_reply, space_info, thread,
};

fn status_envelope(status: &tcode_protocol::SessionStatus) -> EventEnvelope {
    envelope(
        Topic::SessionStatus {
            session_id: status.session_id.clone(),
        },
        ServerEvent::SessionStatusReplaced(Box::new(status.clone())),
    )
}

fn index_envelope(event: ServerEvent) -> EventEnvelope {
    envelope(Topic::Index, event)
}

fn rc_subscribe<E: 'static + Clone>(
    entity: &Model<WorkspaceStore>,
    cx: &mut Driver,
) -> std::rc::Rc<std::cell::RefCell<Vec<E>>>
where
    WorkspaceStore: crate::session::Emits<E>,
{
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.with_client(|cx| {
        let events = events.clone();
        cx.subscribe(entity, move |_, event: &E, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
    });
    events
}

fn answer_archived(
    requests: &async_channel::Receiver<String>,
    replies: &async_channel::Sender<String>,
    link: &tcode_client::HostLink,
    result: Result<tcode_protocol::ArchivedSessions, tcode_protocol::ProtocolError>,
) {
    let query = std::iter::from_fn(|| requests.try_recv().ok())
        .map(|line| tcode_protocol::decode_client_line(&line).unwrap())
        .find(|m| {
            m.payload
                == tcode_protocol::ClientPayload::Query(tcode_protocol::Query::ArchivedSessions)
        })
        .expect("fetches archived threads");
    crate::test_client::push_query(
        replies,
        query.id,
        result.map(tcode_protocol::QueryResponse::ArchivedSessions),
    );
    crate::test_client::poll_link(link);
}

fn archived_reply(
    sessions: Vec<SessionMeta>,
) -> Result<tcode_protocol::ArchivedSessions, tcode_protocol::ProtocolError> {
    Ok(tcode_protocol::ArchivedSessions {
        sessions,
        worktree_shared: Default::default(),
        revision: 0,
    })
}

fn archived_queries(host: &ScriptedHost) -> Vec<u64> {
    host.queries()
        .into_iter()
        .filter_map(|(id, q)| matches!(q, tcode_protocol::Query::ArchivedSessions).then_some(id))
        .collect()
}

struct ScriptedSpace {
    link: tcode_client::HostLink,
    scope: std::rc::Rc<std::cell::RefCell<tcode_protocol::Scope>>,
    requests: std::rc::Rc<std::cell::RefCell<Vec<tcode_protocol::ClientMessage>>>,
    _worker: crate::session::Task<()>,
    _pump: crate::session::Task<()>,
}

impl ScriptedSpace {
    fn new(cx: &mut Driver) -> Self {
        use tcode_protocol::{ClientPayload, CommandResponse, HostMessage, Scope};
        cx.with_client(crate::test_client::init);
        let (to_host, requests) = async_channel::unbounded::<String>();
        let (replies, from_host) = async_channel::unbounded::<String>();
        let link = tcode_client::HostLink::new_remote(to_host, from_host, None);
        let scope = std::rc::Rc::new(std::cell::RefCell::new(Scope::Space {
            space_id: "space-one".into(),
            space_name: "Team".into(),
            projects: vec![project_at("shared", std::path::Path::new("/shared"))],
            providers: vec![tcode_protocol::ScopedProviderChoice {
                provider: ProviderKind::Codex,
                profile_id: Some("team-agent".into()),
                name: "Team agent".into(),
                models: vec![agent::ModelSpec {
                    id: "team-model".into(),
                    display_name: "Team model".into(),
                    is_default: true,
                    options: Vec::new(),
                    hears: false,
                }],
            }],
            policy: tcode_protocol::SpacePolicy::unrestricted(),
        }));
        let recorded = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let worker_scope = scope.clone();
        let worker_recorded = recorded.clone();
        let _pump = cx.with_client(|cx| cx.local.clone()).spawn({
            let link = link.clone();
            async move { link.pump().await }
        });
        let _worker = cx.with_client(|cx| {
            cx.spawn(async move |_| {
                while let Ok(line) = requests.recv().await {
                    let request = tcode_protocol::decode_client_line(&line).unwrap();
                    worker_recorded.borrow_mut().push(request.clone());
                    let scope = worker_scope.borrow().clone();
                    let err_ack = |result| HostMessage::Ack {
                        id: request.id,
                        result,
                    };
                    let err_q = |result| HostMessage::QueryResult {
                        id: request.id,
                        result,
                    };
                    let response = match request.payload {
                        ClientPayload::Subscribe(s)
                            if matches!(s.topic, Topic::RuntimeEvents | Topic::Preview { .. })
                                && scope == Scope::Full =>
                        {
                            err_ack(Ok(CommandResponse::Unit))
                        }
                        ClientPayload::Subscribe(s) => {
                            let event = match (&s.topic, &scope) {
                                (Topic::Scope, _) => ServerEvent::ScopeSnapshot {
                                    scope: scope.clone(),
                                    host_unix_ms: 0,
                                    view_only: false,
                                    home: None,
                                },
                                (
                                    Topic::SpaceIndex { space_id },
                                    Scope::Space {
                                        space_id: sid,
                                        projects,
                                        ..
                                    },
                                ) if space_id == sid => {
                                    let sessions = projects
                                        .first()
                                        .map(|p| {
                                            let mut m =
                                                thread(&p.root, "shared-thread", &p.id, None);
                                            m.updated_at = 100;
                                            m
                                        })
                                        .into_iter()
                                        .collect();
                                    ServerEvent::IndexSnapshot(tcode_protocol::IndexSnapshot {
                                        projects: projects.clone(),
                                        sessions,
                                        summary: Default::default(),
                                    })
                                }
                                (Topic::Index, Scope::Full) => index_snapshot(vec![], vec![]),
                                (Topic::Settings, Scope::Full) => {
                                    ServerEvent::SettingsSnapshot(Settings::default())
                                }
                                (Topic::Providers, Scope::Full) => {
                                    ServerEvent::ProvidersReplaced(Box::default())
                                }
                                _ => {
                                    let rej =
                                        err_ack(Err(tcode_protocol::ProtocolError::out_of_scope(
                                            "subscription outside current space",
                                        )));
                                    if replies
                                        .send(tcode_protocol::encode_line(&rej).unwrap())
                                        .await
                                        .is_err()
                                    {
                                        break;
                                    }
                                    continue;
                                }
                            };
                            HostMessage::Event(EventEnvelope {
                                request_id: Some(request.id),
                                topic: s.topic,
                                event,
                            })
                        }
                        ClientPayload::Command(_) => err_ack(Ok(CommandResponse::Unit)),
                        ClientPayload::Query(tcode_protocol::Query::Hosting { action }) => {
                            let created = matches!(
                                action,
                                tcode_protocol::HostingAction::Spaces(
                                    tcode_protocol::SpaceAction::Create { .. }
                                )
                            );
                            let shared = matches!(
                                action,
                                tcode_protocol::HostingAction::Spaces(
                                    tcode_protocol::SpaceAction::SetProjects { .. }
                                )
                            );
                            let spaces = ["created", "concurrent"]
                                .into_iter()
                                .map(|id| {
                                    space_info(
                                        id,
                                        if shared && id == "created" {
                                            vec!["shared".into()]
                                        } else {
                                            vec![]
                                        },
                                        false,
                                    )
                                })
                                .collect();
                            err_q(Ok(tcode_protocol::QueryResponse::Hosting(hosting_state(
                                "machine",
                                created.then(|| "created".into()),
                                if matches!(action, tcode_protocol::HostingAction::State) {
                                    vec![]
                                } else {
                                    spaces
                                },
                            ))))
                        }
                        ClientPayload::Query(tcode_protocol::Query::Ping) => {
                            err_q(Ok(tcode_protocol::QueryResponse::Pong))
                        }
                        ClientPayload::Query(tcode_protocol::Query::ReadProjectIcon { .. }) => {
                            err_q(Err(tcode_protocol::ProtocolError::new(
                                "not_found",
                                "no project icon",
                            )))
                        }
                        ClientPayload::Unsubscribe(_) => continue,
                        other => panic!("unexpected member request: {other:?}"),
                    };
                    if replies
                        .send(tcode_protocol::encode_line(&response).unwrap())
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
        Self {
            link,
            scope,
            requests: recorded,
            _worker,
            _pump,
        }
    }

    fn store(&mut self, cx: &mut Driver) -> crate::session::Model<WorkspaceStore> {
        let workspace = self.attach_with(None, cx);
        self.wait_baseline(&workspace, cx);
        workspace
    }

    fn attach_with(
        &mut self,
        client: Option<std::rc::Rc<dyn tcode_client::host::ClientHost>>,
        cx: &mut Driver,
    ) -> crate::session::Model<WorkspaceStore> {
        cx.model(|cx| {
            WorkspaceStore::new_attached(
                self.link.clone(),
                WorkspaceAttachment::Remote {
                    host_id: "machine".into(),
                    host_name: "Studio".into(),
                },
                client,
                None,
                cx,
            )
        })
    }

    fn wait_until(
        &self,
        workspace: &crate::session::Model<WorkspaceStore>,
        cx: &mut Driver,
        what: &str,
        ready: impl Fn(&WorkspaceStore) -> bool,
    ) {
        for _ in 0..32 {
            cx.flush();
            if workspace.read_with(cx, |s, _| ready(s)) {
                return;
            }
        }
        panic!("timed out waiting for {what}");
    }

    fn wait_baseline(&self, workspace: &crate::session::Model<WorkspaceStore>, cx: &mut Driver) {
        self.wait_until(workspace, cx, "space baseline", |s| s.baseline_ready());
    }

    fn resolve<T: 'static>(&self, task: crate::session::Task<T>, cx: &mut Driver) -> T {
        let out = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = out.clone();
        cx.with_client(|cx| {
            cx.spawn(async move |_| *slot.borrow_mut() = Some(task.await))
                .detach();
        });
        for _ in 0..32 {
            cx.flush();
            if let Some(value) = out.borrow_mut().take() {
                return value;
            }
        }
        panic!("task did not resolve");
    }
}

#[test]
fn unreadable_member_settings_are_reported_and_never_written_over() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    let saved = serde_json::json!("not this device's settings");
    let device = std::rc::Rc::new(
        crate::test_client::TestHost::named("member", "member-device").with_preferences(
            tcode_client::host::ClientPreferences {
                navigation: Some(serde_json::json!({
                    "member_settings": { "machine:space-one": saved.clone() }
                })),
                ..Default::default()
            },
        ),
    );
    cx.with_client(crate::test_client::init);
    cx.with_client(|cx| crate::device::DevicePreferences::install(device.clone(), cx));
    let mut space = ScriptedSpace::new(cx);
    let workspace = space.attach_with(Some(device.clone()), cx);
    let reported = rc_subscribe::<super::RuntimeEvent>(&workspace, cx);
    space.wait_baseline(&workspace, cx);
    assert!(matches!(
        reported.borrow().as_slice(),
        [super::RuntimeEvent::Error(
            tcode_protocol::RuntimeError::FileUnreadable { .. }
        )]
    ));
    workspace.update(cx, |store, cx| store.cycle_project_sort(cx));
    cx.flush();
    assert_ne!(
        workspace.read_with(cx, |store, _| store.project_sort()),
        Settings::default().project_sort
    );
    assert_eq!(
        device.preferences.borrow().navigation.as_ref().unwrap()["member_settings"]["machine:space-one"],
        saved
    );
}

#[test]
fn what_a_newer_machine_sent_past_this_version_is_said_to_the_user_once() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    cx.with_client(crate::test_client::init);
    let mut space = ScriptedSpace::new(cx);
    let workspace = space.store(cx);
    let reported = rc_subscribe::<super::RuntimeEvent>(&workspace, cx);
    let unreadable = |topic| {
        envelope(
            topic,
            ServerEvent::Unreadable(tcode_protocol::ProtocolError::new(
                tcode_protocol::ProtocolError::UNREADABLE_REPLY,
                "unknown variant `teleported`",
            )),
        )
    };
    workspace.update(cx, |store, cx| {
        store.receive(unreadable(Topic::Settings), cx);
        store.receive(unreadable(Topic::Providers), cx);
    });
    cx.flush();
    let name = workspace.read_with(cx, |store, _| store.remote_host_name().unwrap().to_owned());
    assert_eq!(
        reported.borrow().as_slice(),
        [super::RuntimeEvent::Error(
            tcode_protocol::RuntimeError::External(format!(
                "{name} runs a newer Tcode than this app, and part of what it sent cannot be shown here. Update this app to see it."
            ))
        )]
    );
}

#[test]
fn member_settings_are_saved_among_the_device_preferences() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_client::host::ClientHost as _;
    use tcode_core::settings::SidebarLayout;
    cx.with_client(crate::test_client::init);
    let root = ScratchDir::new("member-settings-saved");
    std::fs::create_dir_all(&*root).unwrap();
    let device = std::rc::Rc::new(tcode_traverse::NativeClientHost::new(
        root.0.clone(),
        "member",
    ));
    cx.with_client(|cx| crate::device::DevicePreferences::install(device.clone(), cx));
    let mut space = ScriptedSpace::new(cx);
    let workspace = space.attach_with(Some(device.clone()), cx);
    space.wait_baseline(&workspace, cx);
    workspace.update(cx, |store, cx| store.cycle_project_sort(cx));
    cx.flush();
    cx.with_client(|cx| {
        crate::device::DevicePreferences::set_sidebar_layout(SidebarLayout::Grouped, cx)
    });
    let sort = workspace.read_with(cx, |store, _| store.project_sort());
    assert_ne!(sort, Settings::default().project_sort);
    let saved = device.load_preferences().unwrap();
    assert_eq!(
        saved.navigation.unwrap()["member_settings"]["machine:space-one"]["project_sort"],
        serde_json::to_value(sort).unwrap()
    );
    assert_eq!(saved.sidebar_layout, Some(SidebarLayout::Grouped));
}

#[test]
fn a_second_account_lists_the_cli_catalog_and_a_third_party_endpoint_only_its_card() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_core::settings::{EnvVar, ProviderProfile, ProviderSettings};
    cx.with_client(crate::test_client::init);
    let (store, _outgoing, incoming, _link, _pump) =
        crate::test_client::scripted_store(WorkspaceAttachment::Local, cx);
    let profile = |settings| ProviderProfile {
        kind: agent::ProviderKind::ClaudeCode,
        settings,
    };
    let mut settings = Settings::default();
    settings.profiles.extend([
        (
            "second-account".to_owned(),
            profile(ProviderSettings {
                home_path: Some("/profile-homes/second-account".into()),
                ..Default::default()
            }),
        ),
        (
            "kimi".to_owned(),
            profile(ProviderSettings {
                env: vec![EnvVar {
                    name: "ANTHROPIC_BASE_URL".into(),
                    value: "https://api.kimi.test/anthropic".into(),
                    sensitive: false,
                }],
                custom_models: vec!["kimi-model".into()],
                ..Default::default()
            }),
        ),
    ]);
    let providers = tcode_protocol::ProvidersStatus {
        model_catalogs: [(
            agent::ProviderKind::ClaudeCode,
            vec![agent::ModelSpec {
                id: "cli-model".into(),
                display_name: "CLI model".into(),
                is_default: true,
                options: Vec::new(),
                hears: false,
            }],
        )]
        .into(),
        ..Default::default()
    };
    for (topic, event) in [
        (Topic::Settings, ServerEvent::SettingsSnapshot(settings)),
        (
            Topic::Providers,
            ServerEvent::ProvidersReplaced(Box::new(providers)),
        ),
    ] {
        crate::test_client::push_event(&incoming, topic, event);
    }
    cx.flush();
    let ids = |store: &WorkspaceStore, profile: &str| {
        store
            .picker_models_for_profile(profile)
            .into_iter()
            .map(|model| model.id)
            .collect::<Vec<_>>()
    };
    store.read_with(cx, |store, _| {
        assert_eq!(ids(store, "claude"), ["cli-model"]);
        assert_eq!(ids(store, "second-account"), ["cli-model"]);
        assert_eq!(ids(store, "kimi"), ["kimi-model"]);
    });
}

#[test]
fn member_scope_seeds_only_the_space_index_and_reseeds_on_reconnect() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_protocol::{ClientPayload, Scope, ServerEvent, Subscription};
    cx.with_client(crate::test_client::init);
    cx.set_reduce_motion(true);
    let mut host = ScriptedSpace::new(cx);
    let workspace = host.store(cx);
    cx.flush();
    workspace.read_with(cx, |store, _| {
        assert_eq!(
            store
                .projects()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["shared"]
        );
        assert_eq!(store.grouped_sessions()[0].sessions[0].id, "shared-thread");
        assert_eq!(store.enabled_profiles()[0].id, "team-agent");
        assert_eq!(
            store.picker_models_for_profile("team-agent")[0].id,
            "team-model"
        );
        assert!(store.settings_hydrated());
    });
    let subscriptions = host
        .requests
        .borrow()
        .iter()
        .filter_map(|req| match &req.payload {
            ClientPayload::Subscribe(sub) => Some(sub.topic.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        subscriptions,
        [
            Topic::Scope,
            Topic::SpaceIndex {
                space_id: "space-one".into()
            }
        ]
    );
    cx.with_client(|cx| {
        crate::device::DevicePreferences::set_sidebar_layout(
            tcode_core::settings::SidebarLayout::Grouped,
            cx,
        )
    });
    let window_state = cx.model(|_| crate::window_state::WindowState::default());
    let (_sidebar, cx) = cx.mount(|_, cx| {
        crate::sidebar::SessionsSidebar::new(vec![workspace.clone()], window_state, cx)
    });
    cx.resize(fuju::Size::new(360., 800.));
    crate::test_frames::draw(cx);
    assert!(cx.bounds("project-header-shared").is_some());
    assert!(cx.bounds("sidebar-thread-shared-thread").is_some());
    *host.scope.borrow_mut() = Scope::Space {
        space_id: "space-two".into(),
        space_name: "Moved".into(),
        projects: vec![project_at("other", std::path::Path::new("/other"))],
        providers: Vec::new(),
        policy: tcode_protocol::SpacePolicy::unrestricted(),
    };
    workspace.update(cx, |store, _| cycle_reconnect(store));
    host.wait_until(&workspace, cx, "new space baseline", |s| {
        s.projects().first().is_some_and(|p| p.id == "other") && s.index_hydrated()
    });
    let requests = host.requests.borrow();
    let new_space = requests
        .iter()
        .find_map(|req| match &req.payload {
            ClientPayload::Subscribe(sub)
                if sub.topic
                    == (Topic::SpaceIndex {
                        space_id: "space-two".into(),
                    }) =>
            {
                Some(sub)
            }
            _ => None,
        })
        .expect("new space index subscription");
    assert_eq!(
        new_space.known_index, None,
        "a new space needs its own baseline"
    );
    drop(requests);
    workspace.read_with(cx, |store, _| {
        assert!(store.enabled_profiles().is_empty());
        assert_eq!(
            store.index_topic(),
            Topic::SpaceIndex {
                space_id: "space-two".into()
            }
        );
    });
    assert!(host.requests.borrow().iter().all(|req| !matches!(
        &req.payload,
        ClientPayload::Subscribe(Subscription {
            topic: Topic::Index
                | Topic::Settings
                | Topic::Providers
                | Topic::RuntimeEvents
                | Topic::Preview { .. }
                | Topic::PreviewSession { .. }
                | Topic::ExternalImport { .. },
            ..
        })
    )));
    assert!(
        cx.update(|_, cx| crate::remote::spaces::for_store(&workspace, cx))
            .is_none()
    );
    *host.scope.borrow_mut() = Scope::Full;
    workspace.update(cx, |store, _| cycle_reconnect(store));
    host.wait_until(&workspace, cx, "full scope baseline", |s| {
        s.scope().is_full() && s.baseline_ready()
    });

    let spaces = cx
        .update(|_, cx| crate::remote::spaces::for_store(&workspace, cx))
        .expect("Full may manage its host without pair-time metadata");
    let created = spaces.update(cx, |s, cx| {
        s.create("Created".into(), Some("shared".into()), cx)
    });
    let created = host.resolve(created, cx).expect("created space");
    assert_eq!(created.id, "created");
    assert!(host.requests.borrow().iter().any(|req| matches!(
        &req.payload,
        ClientPayload::Query(tcode_protocol::Query::Hosting {
            action: tcode_protocol::HostingAction::Spaces(tcode_protocol::SpaceAction::SetProjects { id, .. })
        }) if id == "created"
    )));
    assert_eq!(
        spaces.read_with(cx, |s, _| s.sharing("shared")),
        ["created"]
    );
    *host.scope.borrow_mut() = Scope::Space {
        space_id: "space-one".into(),
        space_name: "Current".into(),
        projects: vec![],
        providers: vec![],
        policy: tcode_protocol::SpacePolicy::unrestricted(),
    };
    let send_full_scope =
        |store: &mut WorkspaceStore, cx: &mut crate::session::ModelCx<WorkspaceStore>| {
            store.receive(
                envelope(
                    Topic::Scope,
                    ServerEvent::ScopeSnapshot {
                        scope: Scope::Full,
                        host_unix_ms: crate::time::now_millis(cx),
                        view_only: false,
                        home: None,
                    },
                ),
                cx,
            );
        };
    workspace.update(cx, |store, cx| {
        let state = tcode_client::ConnectionState::Reconnecting {
            attempt: 1,
            reason: None,
        };
        store.host.set_connection_state(state.clone());
        store.apply_connection_state(state);
        send_full_scope(store, cx);
        assert!(
            !store.can_manage_host(),
            "an uncorrelated scope cannot establish a role while pending"
        );
        cx.changed();
    });
    cx.flush();
    assert!(
        cx.update(|_, cx| crate::remote::spaces::for_store(&workspace, cx))
            .is_none()
    );
    assert!(
        spaces.read_with(cx, |s, _| s.spaces().is_empty()),
        "the cached share badges are invalidated"
    );
    workspace.update(cx, |store, _| {
        let state = tcode_client::ConnectionState::Syncing { path: None };
        store.host.set_connection_state(state.clone());
        store.apply_connection_state(state);
    });
    host.wait_until(&workspace, cx, "moved member baseline", |s| {
        !s.scope().is_full() && s.baseline_ready()
    });
    workspace.update(cx, |store, cx| {
        send_full_scope(store, cx);
        assert!(!store.scope().is_full());
        assert!(store.machine_label().contains("Current"));
    });
    assert!(
        cx.update(|_, cx| crate::remote::spaces::for_store(&workspace, cx))
            .is_none()
    );
}

#[test]
fn member_sidebar_and_read_preferences_change_without_host_commands() {
    let cx = &mut crate::test_frames::Driver::new();
    let mut host = ScriptedSpace::new(cx);
    let workspace = host.store(cx);
    cx.flush();
    host.requests.borrow_mut().clear();
    workspace.update(cx, |store, cx| {
        store.toggle_project_collapsed("shared".into(), cx);
        store.cycle_project_sort(cx);
        store.toggle_favorite_model(
            agent::ProviderKind::Codex,
            None,
            None,
            "team-model".into(),
            cx,
        );
        store.mark_session_unread("shared-thread".into(), cx);
        assert!(store.session_unread("shared-thread"));
        store.dispatch(Command::MarkSessionRead {
            session_id: "shared-thread".into(),
            through: 100,
        });
        assert!(!store.session_unread("shared-thread"));
        assert!(store.is_project_collapsed("shared"));
        assert_eq!(
            store.project_sort(),
            tcode_core::settings::ProjectSort::NameAsc
        );
        assert_eq!(
            store.settings().favorite_models,
            [tcode_core::settings::FavoriteModel::Row {
                provider: agent::ProviderKind::Codex,
                profile_id: None,
                acp_agent_id: None,
                model: "team-model".into(),
            }]
        );
    });
    cx.flush();
    assert!(
        host.requests
            .borrow()
            .iter()
            .all(|request| !matches!(&request.payload, tcode_protocol::ClientPayload::Command(_)))
    );
}

#[cfg(preview_backend)]
#[test]
fn preview_reads_the_attachment_route_when_saved_hosts_are_stale() {
    let cx = &mut crate::test_frames::Driver::new();
    use std::rc::Rc;
    use tcode_client::host::{ClientHost as _, LiveHost};
    let root = crate::store::tests::scratch_root("preview-route");
    let client = Rc::new(tcode_traverse::NativeClientHost::new(root.clone(), "phone"));
    let mut host = tcode_client::pairing::PairedHost {
        host_id: "09e5c592f3234ef329634a0baa6bfe06193be6b64801121d84242af1d27dbecf".into(),
        name: "Machine".into(),
        traverse: Vec::new(),
        relay: None,
        addrs: vec!["192.168.31.5:47420".into()],
        last_connected_unix: None,
        groups: Vec::new(),
        paired: true,
        departures: Vec::new(),
        label: None,
        icon: None,
        version: None,
        space_id: None,
        space_name: None,
    };
    client.remember_host(host.clone()).unwrap();
    struct NoTunnels;
    impl tcode_client::host::TunnelOpener for NoTunnels {
        fn open(
            &self,
            _target: tcode_client::host::StreamTarget,
        ) -> tcode_client::host::TunnelFuture {
            Box::pin(async { Err(std::io::Error::from(std::io::ErrorKind::NotConnected)) })
        }
    }
    let current_host = LiveHost::with_tunnels(host.clone(), std::sync::Arc::new(NoTunnels));
    let (to_host, _outgoing) = async_channel::unbounded();
    let (_incoming, from_host) = async_channel::unbounded();
    let store = cx.model(|cx| {
        WorkspaceStore::new_attached(
            tcode_client::HostLink::new_remote(to_host, from_host, None),
            WorkspaceAttachment::Remote {
                host_id: host.host_id.clone(),
                host_name: host.name.clone(),
            },
            Some(client.clone()),
            Some(current_host.clone()),
            cx,
        )
    });
    host.addrs = vec!["192.168.1.161:47420".into()];
    current_host.authenticated(&host);
    cx.with_client(|cx| assert_eq!(store.read(cx).preview_proxy().unwrap().unwrap().0, host));
    assert_eq!(
        client.load_hosts().unwrap()[0].addrs,
        ["192.168.31.5:47420"]
    );
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(preview_backend)]
#[test]
fn preview_requests_for_an_unviewed_thread_reach_the_panel() {
    let cx = &mut crate::test_frames::Driver::new();
    cx.with_client(crate::markdown::init);
    let (store, _requests, _replies, _link) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    let requests = store.read_with(cx, |store, _| store.remote_preview_requests());
    store.update(cx, |store, cx| {
        store.show_alone("viewed".into(), cx);
        store.receive(
            envelope(
                Topic::Preview {
                    client: tcode_protocol::PreviewClient {
                        id: "this-client".into(),
                        name: "This client".into(),
                        on_host: false,
                    },
                },
                ServerEvent::PreviewRequest {
                    request_id: 7,
                    session_id: "background".into(),
                    request: tcode_protocol::PreviewRequest::Status,
                    part: None,
                },
            ),
            cx,
        );
    });
    let forwarded = requests
        .try_recv()
        .expect("the panel answers for a background thread");
    assert!(matches!(
        forwarded.event,
        ServerEvent::PreviewRequest { request_id: 7, ref session_id, .. } if session_id == "background"
    ));
}

fn cycle_reconnect(store: &mut WorkspaceStore) {
    for state in [
        tcode_client::ConnectionState::Reconnecting {
            attempt: 1,
            reason: None,
        },
        tcode_client::ConnectionState::Syncing { path: None },
    ] {
        store.host.set_connection_state(state.clone());
        store.apply_connection_state(state);
    }
}

#[test]
fn scripted_host_send_waits_for_ack_and_rejection_offers_retry() {
    let cx = &mut crate::test_frames::Driver::new();
    let host = ScriptedHost::manual(WorkspaceAttachment::Local, cx);
    let store = host.store.clone();
    cx.with_client(crate::markdown::init);
    let deliveries = |cx: &Driver| {
        store.read_with(cx, |store, cx| {
            store.delivery_messages_for(store.sole_thread().as_deref(), cx)
        })
    };
    store.update(cx, |store, cx| {
        store.show_alone("scripted".into(), cx);
        store.send_turn_for(
            store.sole_thread().unwrap_or_default(),
            "hello".into(),
            Vec::new(),
        );
    });
    let request = host.take_command();
    assert!(matches!(
        request.payload,
        tcode_protocol::ClientPayload::Command(Command::SendTurn { .. })
    ));
    let key = request.key.clone().unwrap();
    assert_eq!(
        deliveries(cx),
        vec![(key.clone(), "hello".into(), None, false)]
    );
    host.ack(
        request.id,
        Err(tcode_protocol::ProtocolError::new(
            "rejected",
            "Host refused this send",
        )),
    );
    host.poll();
    assert_eq!(
        deliveries(cx),
        vec![(
            key.clone(),
            "hello".into(),
            Some("Host refused this send".into()),
            false
        )]
    );
    assert!(!store.read_with(cx, |store, cx| {
        store.chat_loading_for(store.sole_thread().as_deref(), cx)
    }));

    let window_state = cx.model(|_| crate::window_state::WindowState::default());
    let (_chat, visual) = crate::chat::tests::add_chat_window(cx, |window, cx| {
        crate::chat::ChatView::new(
            store.clone(),
            window_state,
            Some("scripted".to_owned()),
            window,
            cx,
        )
    });
    crate::test_frames::resize(visual, 1024., 700.);
    crate::test_frames::assert_shown(visual, &["retry-delivery", "discard-delivery"]);
    store.update(cx, |store, cx| store.retry_delivery(&key, cx));
    let retry = host.take_command();
    assert_ne!(retry.key, request.key);
    assert_eq!(retry.payload, request.payload);
    host.ack(retry.id, Ok(tcode_protocol::CommandResponse::Unit));
    host.poll();
    let accepted_key = retry.key.unwrap();
    assert_eq!(
        deliveries(cx),
        vec![(accepted_key.clone(), "hello".into(), None, true)]
    );
    let user_ev = |id: String| stored(0, ev::completed(item::user(&id, "hello")));
    store.update(cx, |store, cx| {
        store.receive(
            session_snapshot("scripted", 0, vec![user_ev("unrelated".into())]),
            cx,
        );
        assert_eq!(
            store.delivery_messages_for(store.sole_thread().as_deref(), cx),
            vec![(accepted_key.clone(), "hello".into(), None, true)]
        );
        store.show_alone("another".into(), cx);
        store.receive(
            envelope(
                tcode_protocol::test_support::session_topic("scripted"),
                ServerEvent::SessionEvent(user_ev(format!("local-user-{accepted_key}"))),
            ),
            cx,
        );
        store.threads.remove("scripted");
        store.show_alone("scripted".into(), cx);
        assert!(
            store
                .delivery_messages_for(store.sole_thread().as_deref(), cx)
                .is_empty()
        );
    });
    store.update(cx, |store, _| {
        store.send_turn_for(
            store.sole_thread().unwrap_or_default(),
            "hello".into(),
            Vec::new(),
        )
    });
    let early = host.take_command();
    let early_key = early.key.unwrap();
    store.update(cx, |store, cx| {
        store.show_alone("another".into(), cx);
        store.receive(
            envelope(
                tcode_protocol::test_support::session_topic("scripted"),
                ServerEvent::SessionEvent(user_ev(format!("local-user-{early_key}"))),
            ),
            cx,
        );
    });
    host.ack(early.id, Ok(tcode_protocol::CommandResponse::Unit));
    host.poll();
    store.update(cx, |store, cx| store.show_alone("scripted".into(), cx));
    assert!(
        deliveries(cx).is_empty(),
        "a replica received before its Ack must stay adopted"
    );
    store.update(cx, |store, _| {
        store.send_turn_for(
            store.sole_thread().unwrap_or_default(),
            "discard me".into(),
            Vec::new(),
        )
    });
    let req = host.take_command();
    host.ack(
        req.id,
        Err(tcode_protocol::ProtocolError::new(
            "unknown_session",
            "gone",
        )),
    );
    host.poll();
    store.update(cx, |store, _| {
        store.discard_delivery(req.key.as_ref().unwrap())
    });
    assert!(host.link.failed_commands().is_empty() && host.link.pending_commands().is_empty());
    host.link.close();
}

#[test]
fn archived_list_coalesces_revisions_and_reports_failures() {
    let cx = &mut crate::test_frames::Driver::new();
    let revision_event = |revision| {
        index_envelope(ServerEvent::IndexSummaryReplaced(
            tcode_protocol::IndexSummary {
                archived_revision: revision,
                ..Default::default()
            },
        ))
    };
    let reply_archived = |host: &ScriptedHost, id, revision, title: &str| {
        let mut meta = thread(std::path::Path::new("/archive"), "archived", "p", None);
        meta.title = title.into();
        meta.archived_at = Some(1);
        host.reply_query(
            id,
            Ok(tcode_protocol::QueryResponse::ArchivedSessions(
                tcode_protocol::ArchivedSessions {
                    sessions: vec![meta],
                    worktree_shared: Default::default(),
                    revision,
                },
            )),
        );
    };

    let host = ScriptedHost::manual(WorkspaceAttachment::Local, cx);
    let store = host.store.clone();
    store.update(cx, |s, cx| {
        s.receive(revision_event(10), cx);
        s.hold_archived_sessions(cx);
    });
    cx.flush();
    let asked = archived_queries(&host);
    assert_eq!(asked.len(), 1);
    host.reply_query(
        asked[0],
        Err(tcode_protocol::ProtocolError::new(
            "storage",
            "the archive index is unreadable",
        )),
    );
    host.poll();
    cx.flush();
    store.read_with(cx, |s, _| {
        assert_eq!(
            s.archived_failure(),
            Some("the archive index is unreadable")
        );
        assert!(!s.archived_loading());
    });
    store.update(cx, |s, cx| s.receive(revision_event(10), cx));
    cx.flush();
    assert!(
        archived_queries(&host).is_empty(),
        "same revision is not asked again"
    );
    store.update(cx, |s, cx| s.receive(revision_event(11), cx));
    cx.flush();
    assert_eq!(archived_queries(&host).len(), 1);
    host.link.close();

    let host = ScriptedHost::manual(WorkspaceAttachment::Local, cx);
    let store = host.store.clone();
    store.update(cx, |s, cx| {
        s.receive(revision_event(10), cx);
        s.hold_archived_sessions(cx);
    });
    cx.flush();
    let first = archived_queries(&host);
    assert_eq!(first.len(), 1);
    store.update(cx, |s, cx| {
        s.receive(revision_event(11), cx);
        s.receive(revision_event(12), cx);
    });
    cx.flush();
    reply_archived(&host, first[0], 10, "Stale title");
    host.poll();
    cx.flush();
    let second = archived_queries(&host);
    assert_eq!(second.len(), 1);
    assert!(store.read_with(cx, |s, _| s.archived_loading()));
    reply_archived(&host, second[0], 12, "Current title");
    host.poll();
    cx.flush();
    store.read_with(cx, |s, _| {
        let a = s.archived_replica.as_ref().unwrap();
        assert_eq!(
            (a.revision, a.sessions[0].title.as_str()),
            (12, "Current title")
        );
    });
    store.update(cx, |s, cx| s.receive(revision_event(13), cx));
    cx.flush();
    let third = archived_queries(&host);
    assert_eq!(third.len(), 1);
    reply_archived(&host, third[0], 13, "Renamed again");
    host.poll();
    cx.flush();
    store.update(cx, |s, cx| {
        cycle_reconnect(s);
        s.receive(
            index_envelope(ServerEvent::IndexSnapshot(tcode_protocol::IndexSnapshot {
                summary: tcode_protocol::IndexSummary {
                    archived_revision: 1,
                    ..Default::default()
                },
                sessions: Vec::new(),
                projects: Vec::new(),
            })),
            cx,
        );
    });
    cx.flush();
    let reconnect = archived_queries(&host);
    assert_eq!(reconnect.len(), 1);
    reply_archived(&host, reconnect[0], 1, "New host baseline");
    host.poll();
    cx.flush();
    store.update(cx, |store, cx| {
        assert_eq!(
            store.archived_replica.as_ref().unwrap().sessions[0].title,
            "New host baseline"
        );
        store.hold_archived_sessions(cx);
        store.release_archived_sessions();
        assert!(
            !store.archived_loading(),
            "one view closing keeps another's list"
        );
        store.release_archived_sessions();
        assert!(store.archived_loading());
    });
    host.link.close();
}

#[test]
fn threads_wait_for_baseline_before_rendering_empty() {
    let cx = &mut crate::test_frames::Driver::new();
    cx.with_client(crate::test_client::init);
    for remote in [true, false] {
        let attachment = if remote {
            WorkspaceAttachment::Remote {
                host_id: "test".into(),
                host_name: "Test".into(),
            }
        } else {
            WorkspaceAttachment::Local
        };
        let host = ScriptedHost::manual(attachment, cx);
        let store = host.store.clone();
        let window_state =
            cx.model(|_| crate::window_state::WindowState::default().with_compact(true));
        let (_sidebar, cx) = cx.mount(|_, cx| {
            crate::sidebar::SessionsSidebar::new(vec![store.clone()], window_state, cx)
        });
        crate::test_frames::resize_phone(cx);
        assert_eq!(
            cx.bounds("baseline-loading").is_some(),
            remote,
            "skeleton before Index only over remote link"
        );
        assert!(cx.bounds("threads-empty").is_none());
        store.update(cx, |store, cx| {
            store.receive(
                envelope(
                    Topic::Settings,
                    ServerEvent::SettingsSnapshot(Settings::default()),
                ),
                cx,
            );
            store.receive(index_envelope(index_snapshot(vec![], vec![])), cx);
            cx.emit(super::StoreChange {
                topic: super::TopicKind::Index,
            });
            cx.changed();
        });
        crate::test_frames::draw(cx);
        assert!(
            cx.bounds("threads-empty").is_some(),
            "the baseline replaces what waited for it"
        );
    }
    let unseeded = ScriptedHost::manual_unseeded(WorkspaceAttachment::Local, cx);
    unseeded.store.update(cx, |store, _| {
        store.patch_settings(tcode_protocol::SettingsPatch::WordWrapDiffs(true))
    });
    assert!(
        unseeded
            .link
            .pending_commands()
            .iter()
            .any(|(_, c)| matches!(
                c,
                Command::PatchSettings {
                    patch: tcode_protocol::SettingsPatch::WordWrapDiffs(true)
                }
            ))
    );
    unseeded.link.close();
}

#[test]
fn deleted_thread_keeps_its_pending_and_rejected_send_visible() {
    let cx = &mut crate::test_frames::Driver::new();
    let mut live = LiveHost::new(cx, "tcode-deleted-pending", |disk, root| {
        disk.upsert_project(&project_at("p", root)).unwrap();
        disk.upsert_meta(&thread(root, "deleted", "p", None))
            .unwrap();
    });
    let mux = live.mux();
    let mut elsewhere = attach(&mux);
    let link = live.driver.link.clone();
    let workspace = live.store.clone();
    workspace.update(cx, |store, cx| store.show_alone("deleted".into(), cx));
    live.wait_until(cx, "selected thread", |cx| {
        selected_status(cx, &workspace, "deleted")
    });
    link.set_connection_state(tcode_client::ConnectionState::Reconnecting {
        attempt: 1,
        reason: None,
    });
    workspace.update(cx, |store, _| {
        store.send_turn_for(
            store.sole_thread().unwrap_or_default(),
            "keep my failed send".into(),
            Vec::new(),
        )
    });
    elsewhere.command(
        cx,
        Command::DeleteSession {
            session_id: "deleted".into(),
            remove_worktree: false,
        },
    );
    live.wait_until(cx, "the thread's removal", |cx| {
        workspace.read_with(cx, |store, _| store.thread_meta("deleted").is_none())
    });
    assert_eq!(
        workspace.read_with(cx, |store, _| store.sole_thread()),
        Some("deleted".into())
    );
    link.set_connection_state(tcode_client::ConnectionState::Connected { path: None });
    live.wait_until(cx, "rejected send", |cx| {
        workspace.read_with(cx, |store, cx| {
            store
                .delivery_messages_for(store.sole_thread().as_deref(), cx)
                .iter()
                .any(|(_, _, error, _)| error.is_some())
        })
    });
    workspace.read_with(cx, |store, cx| {
        assert_eq!(store.sole_thread().as_deref(), Some("deleted"));
        assert_eq!(
            store.delivery_messages_for(store.sole_thread().as_deref(), cx)[0].1,
            "keep my failed send"
        );
        assert!(!store.chat_loading_for(store.sole_thread().as_deref(), cx));
    });
    let key = link.failed_commands()[0].0.key.clone();
    workspace.update(cx, |store, _| store.discard_delivery(&key));
    assert!(link.pending_commands().is_empty() && link.failed_commands().is_empty());
    live.shutdown_all(cx, vec![elsewhere]);
}

#[test]
fn rapid_selection_is_immediate_idempotent_and_retires_old_loads() {
    let cx = &mut crate::test_frames::Driver::new();
    let (workspace, outgoing, _incoming, host) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    workspace.update(cx, |store, cx| {
        for index in 0..2 {
            let id = if index % 2 == 0 { "one" } else { "two" };
            store.show_alone(id.into(), cx);
            assert_eq!(store.sole_thread().as_deref(), Some(id));
            assert!(store.session_loading_for(&store.sole_thread().unwrap_or_default()));
            let messages = outgoing.len();
            store.show_alone(id.into(), cx);
            assert_eq!(outgoing.len(), messages, "second tap must send nothing");
            assert_eq!(
                host.subscriptions()
                    .iter()
                    .filter(|sub| matches!(sub.topic, Topic::SessionEvents { .. }))
                    .count(),
                1
            );
            assert_eq!(
                host.subscriptions()
                    .iter()
                    .filter(|sub| matches!(sub.topic, Topic::SessionStatus { .. }))
                    .count(),
                1
            );
        }
        store.receive(
            envelope(
                Topic::SessionEvents {
                    session_id: "one".into(),
                },
                ServerEvent::SessionSnapshot {
                    total: 0,
                    total_turns: 0,
                    truncated: false,
                    from: 0,
                    end: 0,
                    records: vec![],
                },
            ),
            cx,
        );
        assert!(
            store.session_loading_for(&store.sole_thread().unwrap_or_default()),
            "retired load must not replace the skeleton"
        );
        assert!(store.thread_timeline(Some("two"), cx).is_none());
    });
}

#[test]
fn rapid_thread_revisit_keeps_cached_history_when_old_replies_arrive() {
    let cx = &mut crate::test_frames::Driver::new();
    for old_first in [false, true] {
        for empty in [false, true] {
            let (workspace, _outgoing, _incoming, host) =
                crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
            workspace.update(cx, |store, cx| {
                    let topic = Topic::SessionEvents { session_id: "a".into() };
                    store.show_alone("a".into(), cx);
                    let record = |text: &str| StoredEvent::from(AgentEvent::Delta {
                        item_id: "answer".into(), kind: agent::DeltaKind::AssistantText, text: text.into(),
                    });
                    let snap = |request_id, from, end, text: &str| EventEnvelope {
                        request_id: Some(request_id),
                        topic: topic.clone(),
                        event: ServerEvent::SessionSnapshot {
                            from,
                            end,
                            records: if text.is_empty() { vec![] } else { vec![record(text)] },
                            total: end,
                            total_turns: 1,
                            truncated: false,
                        },
                    };
                    let baseline_id = host.subscription_request_id(&topic).unwrap();
                    store.receive(snap(baseline_id, 10, 12, "cached"), cx);
                    host.subscribe(Subscription { topic: topic.clone(), after: Some(12), known_index: None }).unwrap();
                    let old_id = host.subscription_request_id(&topic).unwrap();
                    store.show_alone("b".into(), cx);
                    store.show_alone("a".into(), cx);
                    let current_id = host.subscription_request_id(&topic).unwrap();
                    assert_ne!(old_id, current_id);
                    let reply = |id| {
                        snap(id, 12, if empty { 12 } else { 14 }, if empty { "" } else { " continued" })
                    };
                    for id in if old_first { [old_id, current_id] } else { [current_id, old_id] } {
                        store.receive(reply(id), cx);
                    }
                    store.receive(reply(current_id), cx);
                    let timeline = &store.thread_timeline(Some("a"), cx).unwrap();
                    assert_eq!(timeline.entries.len(), 1);
                    assert!(matches!(&timeline.entries[0].content, EntryContent::Item(ItemContent::AssistantMessage { text, .. }) if text == if empty { "cached" } else { "cached continued" }));
                    let end = if empty { 12 } else { 14 };
                    host.subscribe(Subscription::new(topic.clone())).unwrap();
                    let replacement_id = host.subscription_request_id(&topic).unwrap();
                    let replacement = snap(replacement_id, end, end + 2, "replacement");
                    store.receive(replacement.clone(), cx);
                    store.receive(reply(current_id), cx);
                    store.receive(replacement, cx);
                    let timeline = &store.thread_timeline(Some("a"), cx).unwrap();
                    assert_eq!(timeline.entries.len(), 1);
                    assert!(matches!(&timeline.entries[0].content, EntryContent::Item(ItemContent::AssistantMessage { text, .. }) if text == "replacement"));
                });
        }
    }
}

#[test]
fn paged_history_keeps_event_and_turn_cursors_absolute() {
    let cx = &mut crate::test_frames::Driver::new();
    let (workspace, outgoing, _incoming, host) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    workspace.update(cx, |store, cx| {
        store.show_alone("large".into(), cx);
        let records = (450..500)
            .flat_map(|index| {
                [
                    ev::turn_started(&index.to_string()).into(),
                    ev::user(&format!("user-{index}"), &format!("Message {index}")).into(),
                    ev::assistant(&format!("assistant-{index}"), &format!("Response {index}"))
                        .into(),
                    ev::turn_done(&index.to_string()).into(),
                ]
            })
            .collect();
        store.receive(
            envelope(
                Topic::SessionEvents {
                    session_id: "large".into(),
                },
                ServerEvent::SessionSnapshot {
                    from: 1800,
                    end: 2000,
                    records,
                    total: 2000,
                    total_turns: 500,
                    truncated: false,
                },
            ),
            cx,
        );
        assert_eq!(
            host.subscriptions()
                .iter()
                .find(|sub| matches!(sub.topic, Topic::SessionEvents { .. }))
                .unwrap()
                .after,
            Some(2000)
        );
        while outgoing.try_recv().is_ok() {}
        store.rewind_turn_for(
            store.sole_thread().unwrap_or_default(),
            2,
            None,
            None,
            agent::RewindMode::Conversation,
        );
        let command = tcode_protocol::decode_client_line(&outgoing.try_recv().unwrap()).unwrap();
        assert!(matches!(
            command.payload,
            tcode_protocol::ClientPayload::Command(Command::RewindTurn { turn: 452, .. })
        ));
    });
}

#[test]
fn a_full_remote_device_attributes_only_space_members() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_core::session::{Author, StoredEvent};
    let (workspace, _outgoing, _incoming, _link) = crate::test_client::manual_store(
        WorkspaceAttachment::Remote {
            host_id: "machine".into(),
            host_name: "Machine".into(),
        },
        cx,
    );
    let message = |id: &str, author: Option<Author>| StoredEvent {
        origin: None,
        author,
        sender: None,
        delivery: None,
        ts: Some(1),
        event: ev::user(id, id),
        elided: None,
    };
    let snapshot = |records: Vec<StoredEvent>| {
        envelope(
            Topic::SessionEvents {
                session_id: "shared".into(),
            },
            ServerEvent::SessionSnapshot {
                from: 0,
                end: records.len() as u64,
                total: records.len() as u64,
                records,
                total_turns: 1,
                truncated: false,
            },
        )
    };
    let shared_event = |record: StoredEvent| {
        envelope(
            Topic::SessionEvents {
                session_id: "shared".into(),
            },
            ServerEvent::SessionEvent(record),
        )
    };
    use super::MessageSource::User;
    workspace.update(cx, |store, cx| {
        store.show_alone("shared".into(), cx);
        let source = |store: &WorkspaceStore, id: &str, cx: &ClientUi| {
            store.message_source_for(store.sole_thread().as_deref(), id, cx)
        };
        store.receive(snapshot(vec![message("owner", None)]), cx);
        assert_eq!(source(store, "owner", cx), Some(User(None)));

        let member = Author {
            device_id: "member-device".into(),
            name: "Alex's laptop".into(),
        };
        store.receive(snapshot(vec![message("member", Some(member))]), cx);
        assert_eq!(
            source(store, "member", cx),
            Some(User(Some("Alex's laptop".into())))
        );
        store.receive(shared_event(message("owner", None)), cx);
        assert_eq!(
            source(store, "owner", cx),
            Some(User(Some(crate::tr_s!("member.owner"))))
        );
        assert_eq!(
            source(store, "member", cx),
            Some(User(Some("Alex's laptop".into())))
        );
    });
}

#[test]
fn an_agent_message_names_its_sender_in_the_old_store_order() {
    let cx = &mut crate::test_frames::Driver::new();
    use super::{Arrival, MessageSource};
    use tcode_core::control::action;
    use tcode_core::session::{
        DeliveryHow, MessageDelivery, MessageOrigin, StoredEvent, ThreadRef,
    };
    let (workspace, _outgoing, _incoming, _link) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    let agent = |id: &str, text: &str| StoredEvent {
        origin: Some(MessageOrigin::Agent),
        ..stored(1, ev::user(id, text))
    };
    let sent = |actor: &str, key: &str, message_id: Option<&str>| {
        stored(
            1,
            AgentEvent::ControlAction(agent::ControlAction {
                message_id: message_id.map(str::to_owned),
                ..agent::test_support::control_action(actor, &format!("{actor} title"), key)
            }),
        )
    };
    let thread = |id: &str| ThreadRef {
        thread_id: id.into(),
        title: format!("{id} title"),
        machine: None,
    };
    let callback = format!(
        "{} reported.\nDone.",
        tcode_core::notice::callback_header("kid", None, "Kid")
    );
    let records = vec![
        agent("brief", "Survey the parser."),
        sent("peer", action::SEND_QUEUED, None),
        sent("child", action::SEND_STEERED, None),
        agent("from-peer", "Keep the old bindings."),
        sent("other", action::SEND_QUEUED, None),
        agent("callback", &callback),
        agent("from-other", "Write the table."),
        sent("late", action::SEND_SCHEDULED, Some("lost")),
        sent("known", action::SEND_QUEUED, Some("kept")),
        StoredEvent {
            sender: Some(thread("known")),
            delivery: Some(MessageDelivery {
                how: DeliveryHow::AfterTurn,
                sent_at: None,
                due: None,
                message_id: Some("kept".into()),
            }),
            ..agent("from-known", "Here it is.")
        },
        agent("stray", "Nobody sent this."),
    ];
    let mut status = draft_status();
    status.session_id = "child".into();
    workspace.update(cx, |store, cx| {
        let mut lead = SessionMeta::new(ProviderKind::Codex, "/project".into(), None);
        lead.id = "lead".into();
        lead.title = "lead title".into();
        let mut child = SessionMeta::new(ProviderKind::Codex, "/project".into(), None);
        child.id = "child".into();
        child.parent_session_id = Some("lead".into());
        store.receive(
            index_envelope(index_snapshot(vec![], vec![lead, child])),
            cx,
        );
        store.show_alone("child".into(), cx);
        store.receive(status_envelope(&status), cx);
        store.receive(session_snapshot("child", 0, records), cx);
        let source = |id: &str| store.message_source_for(Some("child"), id, cx);
        assert_eq!(source("brief"), Some(MessageSource::Lead(thread("lead"))));
        assert_eq!(
            source("from-peer"),
            Some(MessageSource::Thread(thread("peer")))
        );
        assert_eq!(
            source("callback"),
            Some(MessageSource::Thread(ThreadRef {
                title: "Kid".into(),
                ..thread("kid")
            }))
        );
        assert_eq!(
            source("from-other"),
            Some(MessageSource::Thread(thread("other")))
        );
        assert_eq!(
            source("from-known"),
            Some(MessageSource::Thread(thread("known")))
        );
        assert_eq!(source("stray"), Some(MessageSource::UnknownThread));
        assert_eq!(
            store.message_arrival_for(Some("child"), "kept", cx),
            Some(Arrival::Stored("from-known".into()))
        );
        assert_eq!(
            store.message_arrival_for(Some("child"), "lost", cx),
            Some(Arrival::Lost)
        );
    });
}

#[test]
fn a_thread_is_reported_read_once_its_conversation_loads() {
    let cx = &mut crate::test_frames::Driver::new();
    let (workspace, outgoing, _incoming, _link) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    let reads = || {
        std::iter::from_fn(|| outgoing.try_recv().ok())
            .filter_map(
                |line| match tcode_protocol::decode_client_line(&line).unwrap().payload {
                    tcode_protocol::ClientPayload::Command(Command::MarkSessionRead {
                        session_id,
                        through,
                    }) => Some((session_id, through)),
                    _ => None,
                },
            )
            .collect::<Vec<_>>()
    };
    let upsert = |id: &str, updated_at| {
        let mut meta =
            SessionMeta::new(ProviderKind::Codex, std::path::PathBuf::from("/tmp"), None);
        meta.id = id.into();
        meta.updated_at = updated_at;
        index_envelope(ServerEvent::IndexUpsertSession(Box::new(meta)))
    };
    workspace.update(cx, |store, cx| {
        store.receive(upsert("left", 100), cx);
        store.receive(upsert("shown", 100), cx);

        store.set_conversation_on_screen(true, cx);
        store.show_alone("left".into(), cx);
        store.leave_threads(cx);
        store.receive(session_snapshot("left", 0, vec![reply(1)]), cx);
        assert_eq!(reads(), [], "left before the conversation loaded");

        store.show_alone("shown".into(), cx);
        assert_eq!(reads(), [], "nothing has loaded yet");
        store.set_conversation_on_screen(false, cx);
        store.receive(session_snapshot("shown", 0, vec![reply(1)]), cx);
        assert_eq!(reads(), [], "loaded behind the thread list");
        store.set_conversation_on_screen(true, cx);
        assert_eq!(reads(), [("shown".to_string(), 100)]);
        store.receive(upsert("left", 110), cx);
        assert_eq!(reads(), [], "unchanged for the thread on screen");

        store.receive(upsert("shown", 120), cx);
        assert_eq!(reads(), [("shown".to_string(), 120)]);

        for (id, through) in [("left", 110), ("shown", 120)] {
            store.receive(
                envelope(
                    Topic::Settings,
                    ServerEvent::LastVisitedChanged([(id.to_owned(), through)].into()),
                ),
                cx,
            );
        }
        store.show_alone("left".into(), cx);
        store.receive(session_snapshot("left", 0, vec![reply(1)]), cx);
        assert_eq!(reads(), [], "the other visit did not erase this one");
        store.receive(upsert("left", 130), cx);
        assert_eq!(reads(), [("left".to_string(), 130)]);
    });
}

fn with_running_turn(
    status: &tcode_protocol::SessionStatus,
    running: Option<tcode_core::session::RunningTurn>,
    question: Option<tcode_core::session::PendingUserInput>,
) -> tcode_protocol::SessionStatus {
    let mut status = status.clone();
    status.activity.turn_running = running.is_some();
    status.activity.working = running.is_some();
    status.running_turn = running;
    status.pending_user_input = question;
    status
}

fn question() -> tcode_core::session::PendingUserInput {
    tcode_core::session::PendingUserInput {
        request_id: "ask".into(),
        parent_item_id: None,
        questions: vec![agent::UserInputQuestion {
            id: "which".into(),
            header: "Next".into(),
            question: "Which way?".into(),
            options: Vec::new(),
            multi_select: false,
            prefill: None,
            optional: false,
        }],
        delivery: agent::UserInputDelivery::Blocking,
    }
}

fn reply(ts: u64) -> StoredEvent {
    stored(ts, ev::assistant(&format!("reply-{ts}"), "working"))
}

fn session_snapshot(session_id: &str, from: u64, records: Vec<StoredEvent>) -> EventEnvelope {
    let end = from + records.len() as u64;
    envelope(
        Topic::SessionEvents {
            session_id: session_id.into(),
        },
        ServerEvent::SessionSnapshot {
            from,
            end,
            records,
            total: end,
            total_turns: 1,
            truncated: from > 0,
        },
    )
}

fn live_turn(workspace: &crate::session::Model<WorkspaceStore>, cx: &Driver) -> Option<u64> {
    workspace.read_with(cx, |store, cx| {
        store
            .with_timeline_for(
                store.sole_thread().as_deref(),
                |timeline| {
                    timeline
                        .turns
                        .last()
                        .filter(|turn| turn.running)
                        .and_then(|turn| turn.start_ts)
                },
                cx,
            )
            .flatten()
    })
}

#[test]
fn the_status_settles_the_running_turn_whichever_topic_arrives_first() {
    let cx = &mut crate::test_frames::Driver::new();
    let status = draft_status();
    let id = status.session_id.clone();
    let status_event = |running: Option<u64>, question| {
        status_envelope(&with_running_turn(
            &status,
            running.map(|turn| tcode_core::session::RunningTurn {
                turn,
                started_at: Some(1_000),
            }),
            question,
        ))
    };
    let snapshot = session_snapshot(
        &id,
        0,
        vec![
            stored(1_000, ev::turn_started("turn")),
            reply(2_000),
            stored(
                3_000,
                AgentEvent::UserInputRequested {
                    request_id: "ask".into(),
                    parent_item_id: None,
                    questions: question().questions,
                    delivery: agent::UserInputDelivery::Blocking,
                },
            ),
        ],
    );
    for status_first in [false, true] {
        let (workspace, _outgoing, _incoming, _link) =
            crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
        let open_question = |cx: &Driver| {
            workspace.read_with(cx, |store, cx| {
                store
                    .composer_state_for(store.sole_thread().as_deref(), cx)
                    .pending_user_input
                    .map(|pending| pending.request_id)
            })
        };
        workspace.update(cx, |store, cx| {
            store.show_alone(id.clone(), cx);
            store.receive(status_envelope(&status), cx);
            store.leave_threads(cx);
            store.show_alone(id.clone(), cx);
            if status_first {
                store.receive(status_event(Some(0), Some(question())), cx);
                store.receive(snapshot.clone(), cx);
            } else {
                store.receive(snapshot.clone(), cx);
                assert_eq!(
                    store.with_timeline_for(store.sole_thread().as_deref(), |t| t.turn_running, cx),
                    Some(false)
                );
                store.receive(status_event(Some(0), Some(question())), cx);
            }
        });
        assert_eq!(live_turn(&workspace, cx), Some(1_000));
        assert_eq!(open_question(cx).as_deref(), Some("ask"));

        workspace.update(cx, |store, cx| {
            store.receive(status_event(Some(1), None), cx)
        });
        assert_eq!(live_turn(&workspace, cx), None);
        assert_eq!(
            workspace.read_with(cx, |store, cx| store.with_timeline_for(
                store.sole_thread().as_deref(),
                |timeline| timeline.turn_running,
                cx,
            )),
            Some(true)
        );

        workspace.update(cx, |store, cx| store.receive(status_event(None, None), cx));
        assert_eq!(live_turn(&workspace, cx), None);
        assert_eq!(open_question(cx), None);
    }
}

#[test]
fn open_threads_each_read_their_own_replica() {
    let cx = &mut crate::test_frames::Driver::new();
    let a = draft_status();
    let mut b = with_running_turn(&a, None, Some(question()));
    b.session_id = "thread-b".into();
    let (workspace, _outgoing, _incoming, _link) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    workspace.update(cx, |store, cx| {
        store.show_alone(a.session_id.clone(), cx);
        store.open_thread(&b.session_id, cx);
        store.receive(status_envelope(&a), cx);
        store.receive(session_snapshot(&a.session_id, 0, vec![reply(1)]), cx);
        store.receive(status_envelope(&b), cx);
        store.receive(session_snapshot(&b.session_id, 0, vec![reply(2)]), cx);
    });
    let shown = |store: &WorkspaceStore, id: &str, cx: &ClientUi| {
        (
            store
                .composer_state_for(Some(id), cx)
                .pending_user_input
                .map(|pending| pending.request_id),
            store.with_timeline_for(
                Some(id),
                |timeline| {
                    timeline
                        .entries
                        .iter()
                        .map(|entry| entry.id.clone())
                        .collect::<Vec<_>>()
                },
                cx,
            ),
        )
    };
    let a_shows = (None, Some(vec!["reply-1".to_string()]));
    let b_shows = (Some("ask".to_string()), Some(vec!["reply-2".to_string()]));
    workspace.read_with(cx, |store, cx| {
        assert_eq!(shown(store, &a.session_id, cx), a_shows);
        assert_eq!(shown(store, &b.session_id, cx), b_shows);
    });

    workspace.update(cx, |store, cx| {
        store.receive(
            status_envelope(&with_running_turn(&a, None, Some(question()))),
            cx,
        );
    });
    workspace.read_with(cx, |store, cx| {
        assert_eq!(
            shown(store, &a.session_id, cx),
            (b_shows.0.clone(), a_shows.1)
        );
        assert_eq!(shown(store, &b.session_id, cx), b_shows);
    });
}

#[test]
fn a_window_cut_inside_the_running_turn_is_timed_from_the_host() {
    let cx = &mut crate::test_frames::Driver::new();
    let status = with_running_turn(
        &draft_status(),
        Some(tcode_core::session::RunningTurn {
            turn: 0,
            started_at: Some(1_000),
        }),
        None,
    );
    let id = status.session_id.clone();
    let (workspace, outgoing, _incoming, _link) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    workspace.update(cx, |store, cx| {
        store.show_alone(id.clone(), cx);
        store.receive(status_envelope(&status), cx);
        store.receive(session_snapshot(&id, 3, vec![reply(4_000)]), cx);
    });
    cx.flush();
    assert_eq!(live_turn(&workspace, cx), Some(1_000));
    assert!(
        !std::iter::from_fn(|| outgoing.try_recv().ok())
            .map(|line| tcode_protocol::decode_client_line(&line).unwrap())
            .any(|request| matches!(
                request.payload,
                tcode_protocol::ClientPayload::Query(
                    tcode_protocol::Query::SessionHistoryPage { .. }
                )
            )),
        "the turn's start comes with the status, not from earlier pages"
    );
}

fn held_window<'a>(store: &'a WorkspaceStore, session_id: &str) -> Option<&'a HeldHistory> {
    store.threads.get(session_id)?.history.as_ref()
}

fn held_history<'a>(store: &'a WorkspaceStore, session_id: &str) -> &'a HeldHistory {
    held_window(store, session_id).expect("a held window")
}

impl WorkspaceStore {
    pub(crate) fn is_archived_in_replica(&self, id: &str) -> bool {
        !self.index_replica.0.iter().any(|meta| meta.id == id)
            && self.index_summary.archived_counts.values().sum::<usize>() > 0
    }

    pub(crate) fn sole_thread(&self) -> Option<String> {
        let open = self.open_threads();
        assert!(open.len() < 2, "more than one thread is open: {open:?}");
        open.into_iter().next()
    }

    pub(crate) fn sole_status(&self, cx: &ClientUi) -> Option<&tcode_protocol::SessionStatus> {
        self.session_status_for(self.sole_thread().as_deref(), cx)
    }

    pub(crate) fn show_alone(
        &mut self,
        session_id: String,
        cx: &mut crate::session::ModelCx<Self>,
    ) {
        self.creation_request_generation = self.creation_request_generation.wrapping_add(1);
        self.draft_fallback_pending = false;
        self.remember_project_of(&session_id);
        for shown in self.open_threads() {
            if shown != session_id {
                self.close_thread(&shown, cx);
            }
        }
        if !self.is_thread_open(&session_id) {
            self.selection_moved_on();
            self.open_thread(&session_id, cx);
        }
        cx.changed();
    }

    pub(crate) fn leave_threads(&mut self, cx: &mut crate::session::ModelCx<Self>) {
        self.selection_moved_on();
        self.draft_fallback_pending = false;
        for shown in self.open_threads() {
            self.close_thread(&shown, cx);
        }
        cx.changed();
    }
}

#[cfg(preview_backend)]
#[test]
fn reclaiming_the_same_preview_after_reconnect_keeps_the_page() {
    use super::{PreviewPlace, PreviewReleased};
    use tcode_protocol::{PreviewClient, PreviewSession, PreviewTab};

    for session_first in [false, true] {
        let cx = &mut Driver::new();
        let (workspace, _outgoing, _incoming, _link) =
            crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
        let releases = rc_subscribe::<PreviewReleased>(&workspace, cx);
        let here = workspace.update(cx, |store, cx| {
            store.show_alone("one".into(), cx);
            PreviewClient {
                id: store.preview.client_id().into(),
                name: "Phone".into(),
                on_host: false,
            }
        });
        let page = PreviewSession {
            session_id: "one".into(),
            renderer: Some(here.clone()),
            tabs: vec![PreviewTab {
                url: Some("http://localhost:5173/".into()),
                canvas: None,
            }],
            ..PreviewSession::default()
        };
        let assignment = |sessions| {
            envelope(
                Topic::Preview {
                    client: here.clone(),
                },
                ServerEvent::PreviewRenderingReplaced(sessions),
            )
        };
        let snapshot = |page| {
            envelope(
                Topic::PreviewSession {
                    session_id: "one".into(),
                },
                ServerEvent::PreviewSessionReplaced(page),
            )
        };
        let send = |cx: &mut Driver, event| {
            workspace.update(cx, |store, cx| store.receive(event, cx));
            cx.flush();
        };
        let place =
            |cx: &Driver| workspace.read_with(cx, |store, cx| store.preview_place("one", cx));
        send(cx, assignment(vec![page.clone()]));
        assert_eq!(place(cx), PreviewPlace::Here);
        let unassigned = snapshot(PreviewSession {
            renderer: None,
            ..page.clone()
        });
        let mut events = [assignment(Vec::new()), unassigned];
        if session_first {
            events.reverse();
        }
        for event in events {
            send(cx, event);
        }
        assert_eq!(place(cx), PreviewPlace::Settling);
        workspace.update(cx, |store, _| {
            assert!(!store.renders_preview("one"));
            store.claim_preview("one");
        });
        send(cx, assignment(vec![page.clone()]));
        assert_eq!(place(cx), PreviewPlace::Here);
        assert!(releases.borrow().is_empty());

        send(cx, assignment(Vec::new()));
        let mut changed = page.clone();
        changed.renderer = None;
        changed.tabs[0].url = Some("http://localhost:5173/other".into());
        send(cx, snapshot(changed));
        assert_eq!(releases.borrow().len(), 1);
        assert_eq!(
            workspace
                .read_with(cx, |store, _| store.preview_url("one"))
                .as_deref(),
            Some("http://localhost:5173/other")
        );

        send(cx, assignment(vec![page.clone()]));
        send(cx, assignment(Vec::new()));
        workspace.update(cx, |store, cx| {
            store.apply_scope(&tcode_protocol::Scope::Full, true, cx);
        });
        send(cx, assignment(vec![page]));
        assert_eq!(releases.borrow().len(), 2);
        assert_eq!(place(cx), PreviewPlace::Settling);
    }
}

#[cfg(preview_backend)]
#[test]
fn show_here_moves_a_threads_preview_between_clients() {
    let desk_cx = &mut Driver::new();
    let laptop_cx = &mut Driver::new();
    use crate::store::{PreviewPlace, PreviewReleased};
    let live = LiveHost::new(desk_cx, "preview-handover", |disk, root| {
        disk.upsert_project(&project_at("p", root)).unwrap();
        disk.upsert_meta(&thread(root, "one", "p", None)).unwrap();
    });
    let mux = live.mux();
    let client = |name: &str, cx: &mut Driver| {
        let connection = mux.attach(
            tcode_protocol::Principal::Full,
            tcode_client::attachment::AttachmentPolicy::network(),
        );
        let mut driver = LocalHostDriver::from_link(tcode_client::HostLink::new(
            connection.to_host,
            connection.from_host,
        ));
        cx.with_client(|cx| {
            crate::device::DevicePreferences::set_device_name(Some(name.into()), cx)
        });
        let store = driver.workspace(cx);
        store.update(cx, |store, cx| store.show_alone("one".into(), cx));
        (driver, store)
    };
    let (mut desk_driver, desk) = client("Desk", desk_cx);
    let (mut laptop_driver, laptop) = client("Laptop", laptop_cx);
    let released = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let _released = desk_cx.with_client(|cx| {
        let released = released.clone();
        cx.subscribe(&desk, move |_, event: &PreviewReleased, _| {
            released.borrow_mut().push(event.session_id.clone())
        })
    });
    let place = |store: &crate::session::Model<WorkspaceStore>, cx: &Driver| {
        store.read_with(cx, |store, cx| store.preview_place("one", cx))
    };
    let mut settle =
        |desk_cx: &mut Driver,
         laptop_cx: &mut Driver,
         what: &str,
         ready: &mut dyn FnMut(&mut Driver, &mut Driver) -> bool| {
            loop {
                desk_driver.step(desk_cx);
                laptop_driver.step(laptop_cx);
                if ready(desk_cx, laptop_cx) {
                    return;
                }
                desk_driver.wait_for_host(what);
            }
        };

    settle(desk_cx, laptop_cx, "the desk renders", &mut |desk_cx, _| {
        desk.update(desk_cx, |store, _| store.claim_preview("one"));
        place(&desk, desk_cx) == PreviewPlace::Here
    });
    let url = "http://localhost:5173/".to_string();
    desk.update(desk_cx, |store, cx| {
        store.set_preview_url("one", url.clone(), cx)
    });
    settle(
        desk_cx,
        laptop_cx,
        "the laptop sees where the page is",
        &mut |_, laptop_cx| {
            laptop.update(laptop_cx, |store, _| store.claim_preview("one"));
            place(&laptop, laptop_cx) == PreviewPlace::Elsewhere("Desk".into())
                && laptop.read_with(laptop_cx, |store, _| store.preview_url("one"))
                    == Some(url.clone())
        },
    );
    assert!(released.borrow().is_empty());

    laptop.update(laptop_cx, |store, cx| store.show_preview_here("one", cx));
    assert_eq!(place(&laptop, laptop_cx), PreviewPlace::Here);
    settle(
        desk_cx,
        laptop_cx,
        "the desk lets its page go",
        &mut |desk_cx, _| {
            place(&desk, desk_cx) == PreviewPlace::Elsewhere("Laptop".into())
                && !released.borrow().is_empty()
        },
    );
    assert_eq!(*released.borrow(), ["one"]);
    assert_eq!(place(&laptop, laptop_cx), PreviewPlace::Here);
    assert_eq!(
        laptop.read_with(laptop_cx, |store, _| store.preview_url("one")),
        Some(url),
        "the page reopens where it was"
    );

    live.shutdown_all(desk_cx, vec![desk_driver, laptop_driver]);
}

#[test]
fn reconnect_replays_current_index_fingerprint_and_retains_replicas_until_baselines_arrive() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_client::{ConnectionFailure, ConnectionState};
    let root = ScratchDir::new("baseline-replay");
    let disk = SessionStore::open_at(root.0.clone()).unwrap();
    disk.upsert_project(&project_at("p", &root)).unwrap();
    disk.upsert_meta(&thread(&root, "one", "p", None)).unwrap();
    for (ts, text) in [(1, "one"), (2, "two"), (3, "three")] {
        disk.append_event(
            "one",
            ts,
            &AgentEvent::Warning {
                message: text.into(),
            },
        )
        .unwrap();
    }
    let host = spawn_host(disk, HostServices::default()).expect("spawn test host");
    let (to_host, requests) = async_channel::unbounded::<String>();
    let replayed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = replayed.clone();
    let host_sender = host.to_host.clone();
    let forwarder = std::thread::spawn(move || {
        while let Ok(line) = requests.recv_blocking() {
            recorded
                .lock()
                .unwrap()
                .push(tcode_protocol::decode_client_line(&line).unwrap());
            if host_sender.send_blocking(line).is_err() {
                break;
            }
        }
        host_sender.close();
    });
    let link = tcode_client::HostLink::new(to_host, host.from_host.clone());
    let mut driver = LocalHostDriver::from_link(link);
    let workspace = driver.workspace(cx);
    workspace.update(cx, |store, cx| store.show_alone("one".into(), cx));
    driver.wait_until(cx, "three records and baseline", |cx| {
        workspace.read_with(cx, |store, _| {
            store.baseline_ready()
                && held_window(store, "one").is_some_and(|held| held.records.len() == 3)
        })
    });
    let link = driver.link.clone();
    driver
        .await_with_events(
            cx,
            link.command(Command::RenameSession {
                session_id: "one".into(),
                title: "Updated live".into(),
            }),
        )
        .unwrap();
    driver.wait_until(cx, "live index upsert", |cx| {
        workspace.read_with(cx, |store, _| {
            store.index_replica.0[0].title == "Updated live"
        })
    });
    let fingerprint = workspace.read_with(cx, |store, _| store.cached_index_fingerprint().unwrap());
    replayed.lock().unwrap().clear();
    workspace.update(cx, |store, cx| {
        let state = ConnectionState::Reconnecting {
            attempt: 2,
            reason: Some(ConnectionFailure::Timeout),
        };
        store.host.set_connection_state(state.clone());
        store.apply_connection_state(state);
        store.receive(
            envelope(
                Topic::Scope,
                ServerEvent::ScopeSnapshot {
                    scope: tcode_protocol::Scope::Full,
                    host_unix_ms: crate::time::now_millis(cx),
                    view_only: false,
                    home: None,
                },
            ),
            cx,
        );
        assert!(!store.baseline_ready());
        let state = ConnectionState::Syncing { path: None };
        store.host.set_connection_state(state.clone());
        store.apply_connection_state(state);
        assert!(!store.threads_loading(), "cached list remains visible");
        assert!(
            !store.chat_loading_for(store.sole_thread().as_deref(), cx),
            "cached thread remains visible"
        );
        assert_eq!(store.sole_thread().as_deref(), Some("one"));
    });
    driver.wait_until(cx, "correlated reconnect baselines", |cx| {
        workspace.read_with(cx, |store, _| store.connection_state().is_connected())
    });
    workspace.read_with(cx, |store, _| {
        assert!(store.baseline_ready());
        assert_eq!(
            held_history(store, "one")
                .records
                .iter()
                .map(|r| r.ts)
                .collect::<Vec<_>>(),
            [Some(1), Some(2), Some(3)]
        );
        let events_sub = store
            .host
            .subscriptions()
            .into_iter()
            .find(|sub| matches!(sub.topic, Topic::SessionEvents { .. }))
            .unwrap();
        assert_eq!(events_sub.after, Some(3));
    });
    let subscriptions = replayed.lock().unwrap();
    let replay = subscriptions
        .iter()
        .find_map(|request| match &request.payload {
            tcode_protocol::ClientPayload::Subscribe(subscription)
                if subscription.topic == Topic::Index =>
            {
                Some(subscription)
            }
            _ => None,
        })
        .expect("replayed index subscription");
    assert_eq!(replay.known_index.as_ref(), Some(&fingerprint));
    drop(subscriptions);
    let reconnecting = ConnectionState::Reconnecting {
        attempt: 3,
        reason: None,
    };
    let syncing = ConnectionState::Syncing { path: None };
    driver.link.set_connection_state(reconnecting.clone());
    driver.link.set_connection_state(syncing.clone());
    let events = driver.link.events();
    let mut deferred_events = Vec::new();
    let scope = smol::block_on(async {
        let mut scope = None;
        let mut unchanged = false;
        loop {
            if unchanged && let Some(scope) = scope.take() {
                break scope;
            }
            let mut next = std::pin::pin!(events.recv());
            let event = std::future::poll_fn(|task_cx| {
                let _ = driver.pump.as_mut().unwrap().as_mut().poll(task_cx);
                next.as_mut().poll(task_cx)
            })
            .await
            .unwrap();
            if matches!(event.event, ServerEvent::ScopeSnapshot { .. }) {
                scope = Some(event);
            } else {
                if let ServerEvent::IndexUnchanged {
                    fingerprint: received,
                    ..
                } = &event.event
                {
                    assert_eq!(received, &fingerprint);
                    unchanged = true;
                }
                deferred_events.push(event);
            }
        }
    });
    assert!(matches!(scope.event, ServerEvent::ScopeSnapshot { .. }));
    workspace.update(cx, |store, cx| {
        store.receive(scope, cx);
        assert!(
            !store.baseline_ready(),
            "Scope alone cannot make old baselines current"
        );
        store.apply_connection_state(reconnecting);
        store.apply_connection_state(syncing);
        assert!(
            !store.baseline_ready(),
            "other current baselines are still pending"
        );
        assert!(
            !store.chat_loading_for(store.sole_thread().as_deref(), cx),
            "cached thread remains visible"
        );
        for event in deferred_events {
            store.receive(event, cx);
        }
    });
    driver.wait_until(cx, "baselines after delayed state notifications", |cx| {
        workspace.read_with(cx, |store, _| store.connection_state().is_connected())
    });
    workspace.read_with(cx, |store, _| {
        assert_eq!(
            store.cached_index_fingerprint().as_ref(),
            Some(&fingerprint)
        );
        assert_eq!(store.index_replica.0[0].title, "Updated live");
    });
    driver.shutdown(cx, &host);
    driver.link.close();
    forwarder.join().unwrap();
}

#[test]
fn a_conversation_whose_terminal_exited_comes_back_with_its_drawer_closed() {
    let cx = &mut crate::test_frames::Driver::new();
    let (workspace, _outgoing, _incoming, _link) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    let mut base = draft_status();
    base.draft = false;
    let status_with = |session_id: &str, open: bool, exited: Option<bool>| {
        let mut status = base.clone();
        status.session_id = session_id.into();
        status.terminal_open = open;
        if let Some(exited) = exited {
            status.terminals = vec![tcode_protocol::TerminalStatus {
                exited,
                ..crate::test_client::terminal_status(1, None, None)
            }];
        }
        status_envelope(&status)
    };
    let terminals = |cx: &Driver| {
        workspace.read_with(cx, |store, cx| {
            store
                .session_status_for(Some("one"), cx)
                .map(|status| status.terminals.clone())
                .unwrap_or_default()
        })
    };
    let drawer_open = |cx: &Driver| {
        workspace.read_with(cx, |store, _| {
            store
                .panel_state_for(store.sole_thread().as_deref())
                .terminal_open
        })
    };

    workspace.update(cx, |store, cx| {
        store.show_alone("one".into(), cx);
        store.receive(status_with("one", false, None), cx);
        store.toggle_terminal_panel_for("one".into(), cx);
        store.receive(status_with("one", true, Some(true)), cx);
    });
    assert!(drawer_open(cx), "the drawer stays while its output is read");

    workspace.update(cx, |store, cx| {
        store.show_alone("two".into(), cx);
        store.receive(status_with("two", false, None), cx);
        store.show_alone("one".into(), cx);
        store.receive(status_with("one", false, None), cx);
    });
    assert!(
        !drawer_open(cx),
        "the drawer opened on a conversation with no shell"
    );
    assert!(terminals(cx).is_empty());
}

#[test]
fn a_command_the_host_refuses_is_shown_in_the_hosts_words() {
    let cx = &mut crate::test_frames::Driver::new();
    let mut host = LiveHost::new(cx, "refused-command", |_, _| {});
    let reported = rc_subscribe::<super::RuntimeEvent>(&host.store, cx);

    host.store.update(cx, |store, _| {
        store.patch_settings(tcode_protocol::SettingsPatch::AutoSettleAfterDays(Some(
            0.5,
        )))
    });
    host.round_trip(cx);
    cx.until(|_| (!reported.borrow().is_empty()).then_some(()));
    let refusal = Settings::default()
        .apply(tcode_core::settings::SettingsPatch::AutoSettleAfterDays(
            Some(0.5),
        ))
        .expect_err("the host refuses half a day");
    assert_eq!(
        reported.borrow().as_slice(),
        [super::RuntimeEvent::Error(
            tcode_protocol::RuntimeError::External(refusal.into())
        )]
    );

    host.shutdown(cx);
}

fn selected_status(
    cx: &Driver,
    workspace: &crate::session::Model<WorkspaceStore>,
    session_id: &str,
) -> bool {
    workspace.read_with(cx, |store, cx| {
        store
            .sole_status(cx)
            .is_some_and(|status| status.session_id == session_id)
    })
}

#[test]
fn settled_pages_are_held_beside_the_index() {
    let cx = &mut crate::test_frames::Driver::new();
    let (store, requests, replies, link) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    let root = std::path::Path::new("/project");
    let carried = tcode_protocol::IndexSnapshot {
        summary: tcode_protocol::IndexSummary {
            settled_counts: [("p".to_owned(), 2)].into(),
            ..Default::default()
        },
        sessions: vec![thread(root, "active", "p", None)],
        projects: Vec::new(),
    };
    let index = || carried.clone();
    let receive_index = |cx: &mut Driver| {
        store.update(cx, |store, cx| {
            store.receive(index_envelope(ServerEvent::IndexSnapshot(index())), cx);
        });
    };
    receive_index(cx);
    let fingerprint =
        tcode_protocol::index_fingerprint(&carried.summary, &carried.sessions, &carried.projects)
            .unwrap();

    let scope = tcode_protocol::SettledScope {
        project_id: Some("p".into()),
        except_projects: Vec::new(),
    };
    store.update(cx, |store, cx| store.want_settled(&scope, 1, cx));
    cx.flush();
    let query = std::iter::from_fn(|| requests.try_recv().ok())
        .map(|line| tcode_protocol::decode_client_line(&line).unwrap())
        .find(|message| {
            message.payload
                == tcode_protocol::ClientPayload::Query(tcode_protocol::Query::SettledSessions {
                    scope: scope.clone(),
                    before: None,
                    limit: 1,
                })
        })
        .expect("the shelf asks for its first row");
    let settled = |id: &str, at: u64| {
        let mut meta = thread(root, id, "p", None);
        meta.settled_at = Some(at);
        meta.settled_override = Some(tcode_core::project::SettledOverride::Settled);
        meta
    };
    crate::test_client::push_query(
        &replies,
        query.id,
        Ok(tcode_protocol::QueryResponse::SettledSessions(
            tcode_protocol::SessionPage {
                sessions: vec![settled("done", 20)],
                ..Default::default()
            },
        )),
    );
    crate::test_client::poll_link(&link);
    cx.flush();

    let held = |cx: &mut Driver| {
        store.read_with(cx, |store, _| {
            let held = store.settled_held();
            (
                held.count(&scope),
                held.reached(&scope, &settled("done", 20)),
                held.reached(&scope, &settled("earlier", 10)),
                store.thread_meta("done").is_some(),
                store.cached_index_fingerprint(),
            )
        })
    };
    let expected = (2, true, false, true, Some(fingerprint));
    assert_eq!(held(cx), expected);
    receive_index(cx);
    assert_eq!(held(cx), expected);
    link.close();
}

#[test]
fn delete_confirmation_counts_archived_descendants() {
    let cx = &mut crate::test_frames::Driver::new();
    let (store, requests, replies, link) =
        crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
    let root = std::path::Path::new("/project");
    let archived = |id: &str, parent: &str| {
        let mut meta = thread(root, id, "p", Some(parent));
        meta.archived_at = Some(1);
        meta
    };
    store.update(cx, |s, cx| {
        s.receive(
            index_envelope(index_snapshot(
                Vec::new(),
                vec![
                    thread(root, "parent", "p", None),
                    thread(root, "other", "p", None),
                ],
            )),
            cx,
        );
    });

    let fetch = |cx: &mut Driver| {
        let count = std::rc::Rc::new(std::cell::Cell::new(None));
        let result = count.clone();
        store.update(cx, |s, cx| {
            let task = s.fetch_deletion_count("parent", cx);
            cx.spawn(async move |_, _| result.set(Some(task.await)))
                .detach();
        });
        cx.flush();
        count
    };

    let count = fetch(cx);
    answer_archived(
        &requests,
        &replies,
        &link,
        archived_reply(vec![
            archived("child", "parent"),
            archived("grandchild", "child"),
        ]),
    );
    cx.flush();
    assert_eq!(count.take(), Some(Ok(3)));

    let count = fetch(cx);
    answer_archived(
        &requests,
        &replies,
        &link,
        Err(tcode_protocol::ProtocolError::new(
            "store",
            "the index could not be read",
        )),
    );
    cx.flush();
    assert_eq!(
        count.take(),
        Some(Err("the index could not be read".to_owned()))
    );
    link.close();
}

#[test]
fn delete_all_archived_counts_unarchived_descendants_once() {
    let cx = &mut crate::test_frames::Driver::new();
    let root = std::path::Path::new("/project");
    let archived = |id: &str, parent: Option<&str>| {
        let mut meta = thread(root, id, "p", parent);
        meta.archived_at = Some(1);
        meta
    };
    let delete_all = |cx: &mut Driver, index, archived| {
        let (store, requests, replies, link) =
            crate::test_client::manual_store(WorkspaceAttachment::Local, cx);
        store.update(cx, |s, cx| {
            s.show_alone("other".into(), cx);
            s.receive(
                index_envelope(index_snapshot(vec![project_at("p", root)], index)),
                cx,
            );
            s.hold_archived_sessions(cx);
        });
        cx.flush();
        answer_archived(&requests, &replies, &link, archived_reply(archived));
        cx.flush();
        let deletion = store.read_with(cx, |s, _| s.archived_deletion()).unwrap();
        let counts = (deletion.archived, deletion.unarchived);
        store.update(cx, |s, _| s.delete_archived(deletion));
        cx.flush();
        let deleted: Vec<String> = std::iter::from_fn(|| requests.try_recv().ok())
            .filter_map(
                |line| match tcode_protocol::decode_client_line(&line).unwrap().payload {
                    tcode_protocol::ClientPayload::Command(Command::DeleteSession {
                        session_id,
                        ..
                    }) => Some(session_id),
                    _ => None,
                },
            )
            .collect();
        link.close();
        (counts, deleted)
    };

    assert_eq!(
        delete_all(
            cx,
            vec![
                thread(root, "child", "p", Some("parent")),
                thread(root, "other", "p", None)
            ],
            vec![archived("parent", None)],
        ),
        ((1, 1), vec!["parent".to_string()])
    );
    assert_eq!(
        delete_all(
            cx,
            vec![thread(root, "other", "p", None)],
            vec![archived("child", Some("parent")), archived("parent", None)],
        ),
        ((2, 0), vec!["parent".to_string()])
    );
}

#[test]
fn archiving_the_viewed_child_returns_to_its_parent() {
    let cx = &mut crate::test_frames::Driver::new();
    let mut host = LiveHost::new(cx, "archive-to-parent", |disk, root| {
        disk.upsert_project(&project_at("p", root))
            .expect("persist project");
        for meta in [
            thread(root, "parent", "p", None),
            thread(root, "child", "p", Some("parent")),
            thread(root, "sibling", "p", None),
        ] {
            disk.upsert_meta(&meta).expect("persist session");
        }
    });
    let workspace = host.store.clone();

    workspace.update(cx, |store, cx| store.show_alone("parent".into(), cx));
    host.wait_until(cx, "parent on screen", |cx| {
        selected_status(cx, &workspace, "parent")
            && workspace.read_with(cx, |store, _| held_window(store, "parent").is_some())
    });
    let parent_cursor = workspace.read_with(cx, |store, _| Some(held_history(store, "parent").end));
    workspace.update(cx, |store, cx| store.show_alone("child".into(), cx));
    host.wait_until(cx, "child selected", |cx| {
        selected_status(cx, &workspace, "child")
    });

    host.command(
        cx,
        Command::ArchiveSession {
            session_id: "child".into(),
        },
    );
    host.wait_until(cx, "child closed", |cx| {
        workspace.read_with(cx, |store, _| !store.is_thread_open("child"))
    });
    place_shown_threads(&workspace, cx);
    workspace.update(cx, |store, cx| assert!(store.show_after_left("child", cx)));
    host.wait_until(cx, "parent reopened", |cx| {
        selected_status(cx, &workspace, "parent")
    });
    workspace.read_with(cx, |store, _| {
        let events_cursor = store
            .host
            .subscriptions()
            .into_iter()
            .find(|subscription| matches!(subscription.topic, Topic::SessionEvents { .. }))
            .map(|subscription| subscription.after);
        assert_eq!(
            events_cursor,
            Some(parent_cursor),
            "the parent resumes from its cursor, not from nothing"
        );
    });
    host.wait_until(cx, "child archived", |cx| archived(cx, &workspace, "child"));

    host.command(
        cx,
        Command::ArchiveSession {
            session_id: "sibling".into(),
        },
    );
    host.wait_until(cx, "sibling archived", |cx| {
        archived(cx, &workspace, "sibling")
    });
    assert!(
        selected_status(cx, &workspace, "parent"),
        "archiving a background thread moved the user"
    );

    host.shutdown(cx);
}

#[test]
fn a_draft_beside_an_open_thread_leaves_it_open() {
    let cx = &mut crate::test_frames::Driver::new();
    let mut host = LiveHost::bare(cx, "draft-beside", |disk, root| {
        disk.upsert_project(&project_at("p", root)).unwrap();
        disk.upsert_meta(&thread(root, "first", "p", None)).unwrap();
    });
    let workspace = host.store.clone();
    workspace.update(cx, |store, cx| store.show_alone("first".into(), cx));
    host.wait_until(cx, "first selected", |cx| {
        selected_status(cx, &workspace, "first")
    });

    let shown = rc_subscribe::<super::ShowThread>(&workspace, cx);
    workspace.update(cx, |store, cx| store.start_draft_beside(Some("first"), cx));
    host.wait_until(cx, "a draft to show", |_| !shown.borrow().is_empty());
    let draft = shown.borrow()[0].session_id.clone();
    workspace.update(cx, |store, cx| store.open_thread(&draft, cx));
    host.wait_until(cx, "a draft in the thread's project", |cx| {
        workspace.read_with(cx, |store, cx| {
            store
                .session_status_for(Some(&draft), cx)
                .is_some_and(|status| status.draft && status.project_id.as_deref() == Some("p"))
        })
    });
    workspace.read_with(cx, |store, _| {
        assert!(store.is_thread_open("first"));
        assert!(
            store
                .host
                .subscribed_topics()
                .contains(&Topic::SessionEvents {
                    session_id: "first".into()
                }),
            "the thread split from still receives its events"
        );
    });

    host.shutdown(cx);
}

#[test]
fn a_baseline_subscribes_every_open_thread() {
    let cx = &mut crate::test_frames::Driver::new();
    let live = LiveHost::new(cx, "baseline-every-thread", |disk, root| {
        disk.upsert_project(&project_at("p", root)).unwrap();
        for id in ["one", "two"] {
            disk.upsert_meta(&thread(root, id, "p", None)).unwrap();
        }
    });
    let mux = live.mux();
    let mut driver = attach(&mux);
    let workspace = cx.model(|cx| {
        let mut store = WorkspaceStore::new_attached(
            driver.link.clone(),
            WorkspaceAttachment::Local,
            None,
            None,
            cx,
        );
        store.open_thread("one", cx);
        store.open_thread("two", cx);
        store
    });
    driver.wait_until(cx, "both threads' baselines", |cx| {
        workspace.read_with(cx, |store, _| store.baseline_ready())
    });
    workspace.read_with(cx, |store, cx| {
        assert!(store.session_status_for(Some("one"), cx).is_some());
        assert!(store.session_status_for(Some("two"), cx).is_some());
    });
    live.shutdown_all(cx, vec![driver]);
}

#[test]
fn index_and_settings_replicas_follow_representative_commands() {
    let cx = &mut crate::test_frames::Driver::new();
    let mut seed_session_id = String::new();
    let mut seed_project_id = String::new();
    let live = LiveHost::new(cx, "tcode-replica-consistency-test", |disk, root| {
        let seed_project = Project::from_root(root.join("seed"));
        let mut seed_session =
            SessionMeta::new(ProviderKind::Codex, seed_project.root.clone(), None);
        seed_session.project_id = Some(seed_project.id.clone());
        seed_session_id = seed_session.id.clone();
        seed_project_id = seed_project.id.clone();
        disk.upsert_project(&seed_project).unwrap();
        disk.upsert_meta(&seed_session).unwrap();
    });
    let mux = live.mux();
    let mut driver = attach(&mux);
    let workspace = driver.workspace(cx);
    driver.wait_until(cx, "initial session index", |cx| {
        workspace.read_with(cx, |store, _| {
            store
                .index_replica
                .0
                .iter()
                .any(|meta| meta.id == seed_session_id)
        })
    });
    let has_seed = |store: &WorkspaceStore| {
        (
            store
                .grouped_sessions()
                .iter()
                .any(|group| group.sessions.iter().any(|meta| meta.id == seed_session_id)),
            store
                .flat_sessions()
                .iter()
                .any(|meta| meta.id == seed_session_id),
        )
    };
    workspace.read_with(cx, |store, _| {
        assert_eq!(has_seed(store), (true, true));
        assert!(store.archived_groups().is_empty());
    });

    let created_root = live.root().join("created");
    std::fs::create_dir_all(&created_root).unwrap();
    driver.command(cx, Command::CreateProject { root: created_root });
    driver.command(
        cx,
        Command::ArchiveSession {
            session_id: seed_session_id.clone(),
        },
    );
    let expected_word_wrap = !workspace
        .read_with(cx, |store, _| store.settings())
        .word_wrap_diffs;
    driver.command(
        cx,
        Command::PatchSettings {
            patch: tcode_protocol::SettingsPatch::WordWrapDiffs(expected_word_wrap),
        },
    );
    driver.wait_until(cx, "index and settings replicas", |cx| {
        workspace.read_with(cx, |store, _| {
            store.index_replica.1.len() == 2
                && !store
                    .index_replica
                    .0
                    .iter()
                    .any(|meta| meta.id == seed_session_id)
                && store.settings_replica.word_wrap_diffs == expected_word_wrap
        })
    });

    workspace.read_with(cx, |store, _| {
        assert_eq!(has_seed(store), (false, false));
        assert_eq!(
            store
                .project_summary(&seed_project_id)
                .map(|(_, count)| count),
            Some(1),
            "the archived thread still counts toward its project"
        );
    });

    let mut fresh_driver = attach(&mux);
    let fresh = fresh_driver.workspace(cx);
    let replicas = |store: &crate::session::Model<WorkspaceStore>, cx: &Driver| {
        store.read_with(cx, |store, _| {
            (
                serde_json::to_value(&store.index_replica.0).unwrap(),
                serde_json::to_value(&store.index_replica.1).unwrap(),
                serde_json::to_value(&store.settings_replica).unwrap(),
            )
        })
    };
    loop {
        driver.step(cx);
        fresh_driver.step(cx);
        if replicas(&workspace, cx) == replicas(&fresh, cx) {
            break;
        }
        driver.wait_for_host("index and settings equal to a fresh client's");
    }

    live.shutdown_all(cx, vec![driver, fresh_driver]);
}

#[test]
fn session_status_replica_matches_live_after_queue_change() {
    let cx = &mut crate::test_frames::Driver::new();
    let mut session_id = String::new();
    let live = LiveHost::with_services(
        cx,
        "tcode-session-status-replica-consistency-test",
        HostServices {
            provider_launcher: tcode_runtime::app::scripted_provider(ProviderKind::Codex).launcher,
            ..HostServices::default()
        },
        |disk, root| {
            let meta = SessionMeta::new(ProviderKind::Codex, root.join("worktree"), None);
            session_id = meta.id.clone();
            disk.upsert_meta(&meta).unwrap();
        },
    );
    let mux = live.mux();
    let mut driver = attach(&mux);
    let workspace = driver.workspace(cx);
    workspace.update(cx, |store, cx| store.show_alone(session_id.clone(), cx));
    driver.wait_until(cx, "selected session status", |cx| {
        workspace.read_with(cx, |store, cx| {
            store
                .sole_status(cx)
                .is_some_and(|status| status.session_id == session_id)
        })
    });
    driver.command(
        cx,
        Command::SendTurn {
            session_id: session_id.clone(),
            text: "queued for replication".into(),
            attachment_paths: Vec::new(),
        },
    );
    driver.command(
        cx,
        Command::AddReviewComment {
            session_id: session_id.clone(),
            comment: ReviewComment::new(
                "src/lib.rs".into(),
                4,
                4,
                ReviewSide::New,
                "Replicated review draft".into(),
                "+changed".into(),
                "turn:0".into(),
                "Turn 1".into(),
                0,
                1,
            ),
        },
    );
    let mut fresh_driver = attach(&mux);
    let fresh = fresh_driver.workspace(cx);
    fresh.update(cx, |store, cx| store.show_alone(session_id.clone(), cx));
    loop {
        driver.step(cx);
        fresh_driver.step(cx);
        let replica = workspace.read_with(cx, |store, cx| store.sole_status(cx).cloned());
        let given = fresh.read_with(cx, |store, cx| store.sole_status(cx).cloned());
        if replica.as_ref().is_some_and(|status| {
            status.queued_messages.len() == 1
                && status.review_comment_drafts.len() == 1
                && given.as_ref() == Some(status)
        }) {
            break;
        }
        driver.wait_for_host("the status a client opening the thread now is given");
    }
    let replica = workspace.read_with(cx, |store, cx| {
        store
            .sole_status(cx)
            .cloned()
            .expect("session status replica")
    });

    assert_eq!(replica.queued_messages.len(), 1);
    assert_eq!(replica.queued_messages[0].text, "queued for replication");
    assert_eq!(replica.review_comment_drafts.len(), 1);
    assert_eq!(
        workspace.read_with(cx, |store, cx| store
            .review_comments_for(store.sole_thread().as_deref(), cx)),
        replica.review_comment_drafts
    );

    live.shutdown_all(cx, vec![driver, fresh_driver]);
}

#[test]
fn rewind_prefills_reach_only_their_client_and_stay_keyed_to_parked_sessions() {
    let cx = &mut crate::test_frames::Driver::new();
    use crate::chat::tests::{record_thread, thread_meta};
    let (first, second) = (
        thread_meta(Some(ProviderKind::ClaudeCode)),
        thread_meta(Some(ProviderKind::ClaudeCode)),
    );
    let scripts = tcode_runtime::app::Scripts::default();
    let mut host = LiveHost::with_services(
        cx,
        "tcode-native-rewind-replica-test",
        HostServices {
            provider_launcher: scripts.launcher(),
            ..HostServices::default()
        },
        |session_store, _| {
            for meta in [&first, &second] {
                record_thread(
                    session_store,
                    meta,
                    (0..2).flat_map(|turn| {
                        [
                            AgentEvent::TurnStarted {
                                turn_id: turn.to_string(),
                            },
                            AgentEvent::TurnCheckpoint {
                                turn_id: turn.to_string(),
                                checkpoint_id: format!("checkpoint-{turn}"),
                            },
                            AgentEvent::TurnCompleted {
                                turn_id: turn.to_string(),
                                status: TurnStatus::Completed,
                                usage: Some(agent::TokenUsage {
                                    used_tokens: Some(1_000),
                                    ..Default::default()
                                }),
                            },
                        ]
                    }),
                );
            }
        },
    );
    let workspace = host.store.clone();
    workspace.update(cx, |store, cx| {
        store.show_alone(first.id.clone(), cx);
        store.open_thread(&second.id, cx);
    });
    host.wait_until(cx, "both threads folded on the host", |cx| {
        workspace.read_with(cx, |store, cx| {
            [&first.id, &second.id].into_iter().all(|id| {
                store
                    .session_status_for(Some(id), cx)
                    .is_some_and(|status| status.session_id == *id && status.usage.is_some())
            })
        })
    });
    let rewound_to = |session_id: &str, checkpoint: &str, cx: &Driver| {
        workspace.read_with(cx, |store, cx| {
            store
                .with_timeline_for(
                    Some(session_id),
                    |timeline| {
                        timeline.entries.iter().any(|entry| {
                            matches!(&entry.content, EntryContent::Rewound(rewound)
                                    if rewound.checkpoint_id == checkpoint)
                        })
                    },
                    cx,
                )
                .unwrap_or_default()
        })
    };
    let answer = |driver: &mut LocalHostDriver,
                  cx: &mut Driver,
                  provider: &tcode_runtime::app::ScriptedProvider,
                  prefill: &str| {
        let (checkpoint_id, mode) = loop {
            if let agent::SessionCommand::Rewind {
                checkpoint_id,
                mode,
                ..
            } = driver.recv(cx, &provider.commands)
            {
                break (checkpoint_id, mode);
            }
        };
        provider
            .events
            .try_send(AgentEvent::RewindCompleted {
                checkpoint_id,
                mode,
                prefill: Some(prefill.into()),
                prefill_attachments: Vec::new(),
                later_history: agent::LaterHistory::Truncated,
                files: None,
                incomplete: None,
                undo_token: None,
            })
            .unwrap();
    };

    let rewind_and_answer = |host: &mut LiveHost,
                             cx: &mut Driver,
                             session_id: &str,
                             turn: usize,
                             provider: &tcode_runtime::app::ScriptedProvider,
                             prefill: &str| {
        workspace.update(cx, |store, _| {
            store.rewind_turn_for(
                session_id.into(),
                turn,
                None,
                None,
                agent::RewindMode::Conversation,
            )
        });
        answer(&mut host.driver, cx, provider, prefill);
    };

    let provider = scripts.script(ProviderKind::ClaudeCode);
    rewind_and_answer(
        &mut host,
        cx,
        &first.id,
        1,
        &provider,
        "first parked prefill",
    );
    host.wait_until(cx, "the first thread's prompt back", |cx| {
        workspace.read_with(cx, |store, cx| {
            store.composer_text_waiting_for(Some(&first.id), cx)
        })
    });
    host.command(
        cx,
        Command::RewindTurn {
            session_id: first.id.clone(),
            turn: 0,
            steer: None,
            checkpoint_id: None,
            mode: agent::RewindMode::Conversation,
            client_id: Some("another-client".into()),
        },
    );
    answer(&mut host.driver, cx, &provider, "asked elsewhere");
    host.wait_until(cx, "the other client's rewind", |cx| {
        rewound_to(&first.id, "checkpoint-0", cx)
    });
    host.round_trip(cx);
    let provider = scripts.script(ProviderKind::ClaudeCode);
    rewind_and_answer(
        &mut host,
        cx,
        &second.id,
        1,
        &provider,
        "second parked prefill",
    );
    host.wait_until(cx, "the second thread's prompt back", |cx| {
        workspace.read_with(cx, |store, cx| {
            store.composer_text_waiting_for(Some(&second.id), cx)
        })
    });

    for (session_id, text) in [
        (&first.id, "first parked prefill"),
        (&second.id, "second parked prefill"),
    ] {
        assert_eq!(
            workspace.update(cx, |store, cx| store
                .take_native_rewind_prefill_for(Some(session_id), cx)),
            Some(crate::store::RewindPrefill {
                text: text.into(),
                attachments: Vec::new(),
            }),
            "each thread's composer gets the prompt this client asked for there"
        );
    }

    host.shutdown(cx);
}

#[test]
fn deleting_a_background_project_keeps_the_selected_thread() {
    let cx = &mut crate::test_frames::Driver::new();
    let mut host = LiveHost::new(cx, "remove-project-draft-ui", |disk, root| {
        for project in ["doomed", "kept"] {
            disk.upsert_project(&project_at(project, root))
                .expect("persist project");
        }
        disk.upsert_meta(&thread(root, "kept-thread", "kept", None))
            .expect("persist session");
    });
    let workspace = host.store.clone();
    let project_root = host.root().to_path_buf();

    workspace.update(cx, |store, cx| {
        store.start_draft("doomed".into(), project_root, cx)
    });
    host.wait_until(cx, "draft for the doomed project", |cx| {
        workspace.read_with(cx, |store, cx| {
            store.sole_status(cx).is_some_and(|status| {
                status.draft && status.project_id.as_deref() == Some("doomed")
            })
        })
    });

    workspace.update(cx, |store, cx| store.show_alone("kept-thread".into(), cx));
    host.wait_until(cx, "kept thread selected", |cx| {
        selected_status(cx, &workspace, "kept-thread")
    });
    workspace.update(cx, |store, _| store.delete_project("doomed".into()));
    host.wait_until(cx, "project removed", |cx| {
        workspace.read_with(cx, |store, _| {
            !store
                .index_replica
                .1
                .iter()
                .any(|project| project.id == "doomed")
        })
    });
    assert!(
        selected_status(cx, &workspace, "kept-thread"),
        "deleting a background project moved the user"
    );

    host.shutdown(cx);
}

#[test]
fn active_threads_lead_with_those_that_want_the_user_then_those_still_going() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_protocol::{
        BackgroundActivity, IndexSnapshot, IndexSummary, SessionActivity, ThreadWakes,
    };
    let host = ScriptedHost::local(cx);
    let project = tcode_core::project::Project::from_root("/project".into());
    let threads = [
        ("background-unread", 5, 49_000, false, false, true),
        ("background-read", 6, 48_000, false, false, false),
        ("wakes-unread", 7, 47_000, false, false, true),
        ("wakes-read", 8, 46_000, false, false, false),
        ("idle-renamed", 9_000, 100_000, false, false, false),
        ("working-unread", 3, 45_000, false, true, true),
        ("unread", 2, 40_000, false, false, true),
        ("idle-recent", 10, 900_000, false, false, false),
        ("waiting", 1, 1_000, true, true, false),
        ("working", 4, 50_000, false, true, false),
    ];
    let (mut sessions, mut activity) = (
        Vec::with_capacity(threads.len()),
        std::collections::HashMap::new(),
    );
    for &(id, updated, at, waiting, working, unread) in &threads {
        let mut meta = SessionMeta::new(agent::ProviderKind::Codex, "/project".into(), None);
        meta.id = id.into();
        meta.project_id = Some(project.id.clone());
        meta.created_at = 1;
        meta.updated_at = updated;
        sessions.push(meta);
        activity.insert(
            id.to_owned(),
            SessionActivity {
                working,
                turn_running: working,
                background: BackgroundActivity {
                    tasks: u32::from(id.starts_with("background")),
                    agents: 0,
                },
                wakes: ThreadWakes {
                    notify: u32::from(id.starts_with("wakes")),
                    ..Default::default()
                },
                waiting_for_input: waiting,
                settle_blocked: working,
                unread,
                last_activity_at: Some(at),
                ..crate::test_client::session_activity()
            },
        );
    }
    host.seed_settings(Default::default());
    host.push(
        Topic::Index,
        ServerEvent::IndexSnapshot(IndexSnapshot {
            sessions,
            projects: vec![project],
            summary: IndexSummary {
                activity,
                ..Default::default()
            },
        }),
    );
    let mut driver = LocalHostDriver::from_link(host.link.clone());
    driver.wait_until(cx, "the threads", |cx| {
        host.store
            .read_with(cx, |store, _| !store.flat_sessions().is_empty())
    });
    let listed: Vec<String> = host.store.read_with(cx, |store, _| {
        store
            .flat_sessions()
            .into_iter()
            .map(|meta| meta.id)
            .collect()
    });
    assert_eq!(
        listed,
        [
            "waiting",
            "unread",
            "working",
            "background-unread",
            "background-read",
            "wakes-unread",
            "wakes-read",
            "working-unread",
            "idle-recent",
            "idle-renamed"
        ]
    );
}

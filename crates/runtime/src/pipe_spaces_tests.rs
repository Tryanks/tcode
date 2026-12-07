use super::*;
use agent::test_support::{TempDir, ev};
use agent::{AgentEvent, ItemContent, ProviderKind, SessionCommand};
use std::path::PathBuf;
use tcode_core::project::{Project, SessionMeta};
use tcode_core::session::Author;
use tcode_core::settings::{EnvVar, ProviderProfile, ProviderSettings, Settings};
use tcode_protocol::test_support::{cmd, session_topic, status_topic};
use tcode_protocol::{
    AgentGrant, AgentScope, IndexSnapshot, ModelGrant, Scope, SpaceApproval, SpacePolicy,
};
use tcode_services::settings::SettingsStore;
use tcode_services::store::Mutation;

struct SpaceHost {
    dir: TempDir,
    host: SpawnedHost,
    store: SessionStore,
    a: Project,
    b: Project,
    next_id: u64,
    events: Vec<EventEnvelope>,
    provider: crate::app::ScriptedProvider,
}

impl SpaceHost {
    fn new() -> Self {
        let dir = TempDir::new("spaces");
        let root = dir.path();
        let (a, b) = (
            Project::from_root(root.join("A")),
            Project::from_root(root.join("B")),
        );
        std::fs::create_dir_all(&a.root).unwrap();
        std::fs::create_dir_all(&b.root).unwrap();
        std::fs::write(a.root.join("visible.txt"), b"A").unwrap();
        std::fs::write(b.root.join("private.txt"), b"B").unwrap();
        let store = SessionStore::open_at(root.to_path_buf()).unwrap();
        let mut mutations = vec![
            Mutation::upsert_project(a.clone()),
            Mutation::upsert_project(b.clone()),
        ];
        for (id, project, updated_at, archived_at) in [
            ("a", &a, 10, None),
            ("b", &b, 20, None),
            ("archived-a", &a, 5, Some(5)),
            ("archived-b", &b, 6, Some(6)),
        ] {
            let mut meta = SessionMeta::new(ProviderKind::Codex, project.root.clone(), None);
            meta.id = id.into();
            meta.title = id.into();
            meta.project_id = Some(project.id.clone());
            meta.updated_at = updated_at;
            meta.archived_at = archived_at;
            meta.resume_cursor = Some(agent::ResumeCursor(serde_json::json!({"thread_id": id})));
            mutations.push(Mutation::upsert_meta(meta));
            mutations.push(
                Mutation::append_event(id, updated_at, &ev::user(&format!("user-{id}"), "needle"))
                    .unwrap(),
            );
        }
        store.apply(&mutations).unwrap();
        let mut settings = Settings {
            auto_settle_after_days: None,
            ..Settings::default()
        };
        settings.profiles.insert(
            "shared-profile".into(),
            ProviderProfile {
                kind: ProviderKind::Codex,
                settings: ProviderSettings {
                    display_name: Some("Team model".into()),
                    custom_models: vec!["team-model".into()],
                    env: vec![EnvVar {
                        name: "BASE_URL".into(),
                        value: "https://private-endpoint.invalid".into(),
                        sensitive: false,
                    }],
                    ..ProviderSettings::default()
                },
            },
        );
        SettingsStore::new(store.root().clone())
            .save(&settings)
            .unwrap();
        store
            .save_models(
                ProviderKind::Codex,
                &[
                    agent::ModelSpec {
                        id: "native-default".into(),
                        display_name: "Native default".into(),
                        is_default: true,
                        options: Vec::new(),
                    },
                    agent::ModelSpec {
                        id: "native-other".into(),
                        display_name: "Native other".into(),
                        is_default: false,
                        options: Vec::new(),
                    },
                ],
            )
            .unwrap();
        let provider = crate::app::scripted_provider(ProviderKind::Codex);
        let host = spawn_host(
            store.clone(),
            HostServices {
                ai_title_generation: false,
                provider_launcher: provider.launcher.clone(),
                ..HostServices::default()
            },
        )
        .unwrap();
        Self {
            dir,
            host,
            store,
            a,
            b,
            next_id: 1,
            events: Vec::new(),
            provider,
        }
    }

    fn member(&self, device: &str) -> Principal {
        self.member_under(device, 1, SpacePolicy::unrestricted())
    }

    fn member_under(&self, device: &str, revision: u64, policy: SpacePolicy) -> Principal {
        Principal::Space {
            policy_revision: revision,
            space_id: "space-a".into(),
            space_name: "Team A".into(),
            project_ids: vec![self.a.id.clone()],
            device_id: device.into(),
            device_name: format!("Member {device}"),
            policy,
        }
    }

    fn start_next_turn(&mut self, turn_id: &str) -> String {
        let SessionCommand::SendTurn {
            delivery_id, text, ..
        } = crate::app::next_command_blocking(&self.provider.commands).unwrap()
        else {
            panic!("send command")
        };
        self.provider
            .events
            .send_blocking(AgentEvent::TurnAccepted { delivery_id })
            .unwrap();
        self.provider
            .events
            .send_blocking(ev::turn_started(turn_id))
            .unwrap();
        let turn = turn_id.to_owned();
        self.event(|e| matches!(&e.event, ServerEvent::SessionEvent(r) if matches!(&r.event, AgentEvent::TurnStarted { turn_id } if *turn_id == turn)));
        text
    }

    fn recv(&mut self) -> HostMessage {
        let line = self
            .host
            .from_host
            .recv_blocking()
            .expect("the host replies before it stops");
        let message = tcode_protocol::decode_host_line(&line).unwrap();
        if let HostMessage::Event(event) = &message {
            self.events.push(event.clone());
        }
        message
    }

    fn request(&mut self, principal: Principal, payload: ClientPayload) -> HostMessage {
        let id = self.next_id;
        self.next_id += 1;
        self.host
            .to_host
            .send_blocking(
                tcode_protocol::encode_line(&ClientMessage {
                    id,
                    key: None,
                    principal: Some(principal),
                    payload,
                })
                .unwrap(),
            )
            .unwrap();
        loop {
            let message = self.recv();
            if matches!(&message, HostMessage::Ack { id: reply, .. } | HostMessage::QueryResult { id: reply, .. } if *reply == id)
            {
                return message;
            }
        }
    }

    fn command(&mut self, principal: Principal, command: Command) -> CommandResponse {
        match self.request(principal, ClientPayload::Command(command)) {
            HostMessage::Ack {
                result: Ok(response),
                ..
            } => response,
            reply => panic!("command failed: {reply:?}"),
        }
    }

    fn query(&mut self, principal: Principal, query: Query) -> QueryResponse {
        match self.request(principal, ClientPayload::Query(query)) {
            HostMessage::QueryResult {
                result: Ok(response),
                ..
            } => response,
            reply => panic!("query failed: {reply:?}"),
        }
    }

    fn subscribe(&mut self, principal: Principal, topic: Topic) {
        assert!(matches!(
            self.request(
                principal,
                ClientPayload::Subscribe(Subscription::new(topic))
            ),
            HostMessage::Ack { result: Ok(_), .. }
        ));
    }

    fn event(&mut self, predicate: impl Fn(&EventEnvelope) -> bool) -> EventEnvelope {
        loop {
            if let Some(index) = self.events.iter().position(&predicate) {
                return self.events.remove(index);
            }
            self.recv();
        }
    }

    fn draft(&mut self, principal: Principal, project: Project, cwd: PathBuf) -> String {
        match self.command(
            principal,
            Command::StartDraft {
                project_id: project.id,
                cwd,
            },
        ) {
            CommandResponse::SessionId(Some(id)) => id,
            reply => panic!("draft response: {reply:?}"),
        }
    }

    fn finish(mut self) -> Vec<tcode_core::session::StoredEvent> {
        self.command(Principal::Full, Command::ShutdownAllAndFlush);
        let root = self.store.root().clone();
        let stopped = self.host.stopped.clone();
        drop(self.host);
        stopped.recv_blocking().unwrap();
        drop(self.store);
        let reopened = SessionStore::open_at(root).unwrap();
        let records = reopened.read_events("a").unwrap();
        reopened.close().unwrap();
        let _ = &self.dir;
        records
    }
}

fn denied(reply: HostMessage) {
    let error = match reply {
        HostMessage::Ack { result: Err(e), .. }
        | HostMessage::QueryResult { result: Err(e), .. } => e,
        reply => panic!("expected refusal: {reply:?}"),
    };
    assert_eq!(error.code, "out_of_scope");
    assert!(!error.message.contains('/'));
}

#[test]
fn space_index_and_scope_project_only_the_members_projects() {
    let mut host = SpaceHost::new();
    let member = host.member("one");
    let topic = Topic::SpaceIndex {
        space_id: "space-a".into(),
    };
    host.subscribe(member.clone(), topic.clone());
    let ServerEvent::IndexSnapshot(IndexSnapshot {
        projects,
        sessions,
        summary,
    }) = host
        .event(|e| e.topic == topic && e.request_id.is_some())
        .event
    else {
        panic!("index snapshot")
    };
    assert_eq!(projects, [host.a.clone()]);
    assert_eq!(
        sessions.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["a"]
    );
    assert_eq!(
        (
            summary.archived_counts.get(&host.a.id),
            summary.archived_counts.len()
        ),
        (Some(&1), 1)
    );
    assert_eq!(summary.activity.keys().collect::<Vec<_>>(), ["a"]);

    host.subscribe(member.clone(), Topic::Scope);
    let scope = host.event(|e| e.topic == Topic::Scope && e.request_id.is_some());
    let ServerEvent::ScopeSnapshot {
        scope: Scope::Space {
            projects,
            providers,
            ..
        },
        ..
    } = &scope.event
    else {
        panic!("space scope")
    };
    assert_eq!(projects, &[host.a.clone()]);
    let profile = providers
        .iter()
        .find(|c| c.profile_id.as_deref() == Some("shared-profile"))
        .unwrap();
    assert_eq!(profile.name, "Codex (Team model)");
    assert!(profile.models.iter().any(|m| m.id == "team-model"));
    let wire = serde_json::to_string(&scope).unwrap();
    assert!(
        !wire.contains("private-endpoint")
            && !wire.contains("BASE_URL")
            && !wire.contains("secrets")
    );

    host.events.clear();
    let mut stale = member.clone();
    if let Principal::Space {
        project_ids,
        policy_revision,
        ..
    } = &mut stale
    {
        project_ids.push(host.b.id.clone());
        *policy_revision = 0;
    }
    host.query(stale.clone(), Query::Ping);
    if let Principal::Space {
        policy_revision, ..
    } = &mut stale
    {
        *policy_revision = 2;
    }
    host.request(
        stale,
        ClientPayload::Unsubscribe(Subscription::new(status_topic("b"))),
    );
    host.command(
        Principal::Full,
        Command::RenameSession {
            session_id: "b".into(),
            title: "Private B".into(),
        },
    );
    let extra = host.b.root.join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    host.command(Principal::Full, cmd::create_project(extra));
    host.query(Principal::Full, Query::Ping);
    assert!(
        !host
            .events
            .iter()
            .any(|e| e.topic == topic || e.topic == Topic::Scope)
    );
    let b = host.draft(Principal::Full, host.b.clone(), host.b.root.clone());
    let far_future = tcode_protocol::TurnDue::AtUnixSecs(u64::from(u32::MAX));
    host.command(Principal::Full, cmd::schedule(&b, "later B", far_future));
    host.query(member.clone(), Query::Ping);
    assert!(!host.events.iter().any(|e| e.topic == topic));
    let a = host.draft(member.clone(), host.a.clone(), host.a.root.clone());
    host.command(member, cmd::schedule(&a, "later A", far_future));
    let added = host.event(|e| {
        e.topic == topic && matches!(&e.event, ServerEvent::IndexUpsertSession(m) if m.id == a)
    });
    assert!(added.request_id.is_none());
    host.query(Principal::Full, Query::Ping);
    host.events.clear();
    host.command(
        Principal::Full,
        Command::ArchiveSession {
            session_id: "b".into(),
        },
    );
    host.query(Principal::Full, Query::Ping);
    assert!(!host.events.iter().any(|e| e.topic == topic));
    let mut revision = summary.archived_revision;
    for (command, count) in [
        (
            Command::ArchiveSession {
                session_id: "a".into(),
            },
            2,
        ),
        (
            Command::UnarchiveSession {
                session_id: "a".into(),
            },
            1,
        ),
        (
            Command::ArchiveSession {
                session_id: "a".into(),
            },
            2,
        ),
    ] {
        host.events.clear();
        host.command(Principal::Full, command);
        let project_id = host.a.id.clone();
        let ServerEvent::IndexSummaryReplaced(summary) = host
            .event(|e| e.topic == topic && matches!(&e.event, ServerEvent::IndexSummaryReplaced(s) if s.archived_counts.get(&project_id) == Some(&count)))
            .event
        else {
            panic!("space archive summary")
        };
        assert!(summary.archived_revision > revision);
        revision = summary.archived_revision;
        let QueryResponse::ArchivedSessions(archive) =
            host.query(host.member("one"), Query::ArchivedSessions)
        else {
            panic!("space archive")
        };
        assert_eq!(archive.revision, revision);
    }
    host.request(
        host.member("one"),
        ClientPayload::Unsubscribe(Subscription::new(topic.clone())),
    );
    host.subscribe(host.member("one"), topic.clone());
    let ServerEvent::IndexSnapshot(index) = host
        .event(|e| e.topic == topic && e.request_id.is_some())
        .event
    else {
        panic!("reconnected index")
    };
    assert!(index.summary.archived_revision >= revision && index.projects == [host.a.clone()]);
    host.finish();
}

#[test]
fn space_refuses_foreign_sessions_paths_terminals_and_host_subscriptions() {
    let mut host = SpaceHost::new();
    let member = host.member("one");
    for command in [
        Command::CreateNewProject {
            name: "outside-space".into(),
            parent: None,
        },
        Command::StartScratchDraft,
        Command::MarkSessionUnread {
            session_id: "a".into(),
        },
        Command::MarkSessionRead {
            session_id: "a".into(),
            through: u64::MAX,
        },
        Command::ShowPreviewHere {
            session_id: "a".into(),
            client_id: "member-device".into(),
            take_over: true,
        },
        Command::MoveSession {
            session_id: "a".into(),
            project_id: host.b.id.clone(),
            cwd: None,
        },
        Command::MoveSession {
            session_id: "b".into(),
            project_id: host.a.id.clone(),
            cwd: None,
        },
    ] {
        denied(host.request(member.clone(), ClientPayload::Command(command)));
    }
    for topic in [
        Topic::Index,
        Topic::Settings,
        Topic::Providers,
        Topic::RuntimeEvents,
        Topic::Preview {
            client: tcode_protocol::PreviewClient {
                id: "member-device".into(),
                name: "Member device".into(),
                on_host: false,
            },
        },
        Topic::PreviewSession {
            session_id: "a".into(),
        },
        Topic::DevServers {
            session_id: "a".into(),
        },
        Topic::ExternalImport {
            project_id: host.a.id.clone(),
        },
        Topic::StorageMigration,
        Topic::DiskUsage,
        Topic::SpaceIndex {
            space_id: "other".into(),
        },
        session_topic("b"),
        status_topic("b"),
        Topic::SessionPlan {
            session_id: "b".into(),
        },
        Topic::GitStatus {
            session_id: "b".into(),
        },
        session_topic("unknown"),
    ] {
        denied(host.request(
            member.clone(),
            ClientPayload::Subscribe(Subscription::new(topic)),
        ));
    }
    denied(host.request(
        member.clone(),
        ClientPayload::Command(cmd::send("b", "forged")),
    ));
    denied(host.request(
        member.clone(),
        ClientPayload::Query(Query::ReadFileBytes {
            path: host.b.root.join("private.txt"),
            max_bytes: None,
        }),
    ));
    denied(host.request(
        member.clone(),
        ClientPayload::Query(Query::ReadItemOutput {
            session_id: "a".into(),
            item_id: "foreign-tool".into(),
        }),
    ));
    for session_id in ["a", "b"] {
        denied(host.request(
            member.clone(),
            ClientPayload::Query(Query::ReadItemImage {
                session_id: session_id.into(),
                item_id: "foreign-tool".into(),
                image_index: 0,
                max_bytes: None,
            }),
        ));
    }
    assert_eq!(
        host.query(
            member.clone(),
            Query::ReadFileBytes {
                path: host.a.root.join("visible.txt"),
                max_bytes: None
            }
        ),
        QueryResponse::FileBytes(b"A".to_vec())
    );
    host.subscribe(member.clone(), status_topic("a"));
    denied(host.request(
        member.clone(),
        ClientPayload::Command(Command::SendTurn {
            session_id: "a".into(),
            text: "attachment".into(),
            attachment_paths: vec![host.a.root.join("visible.txt")],
        }),
    ));
    denied(host.request(
        member.clone(),
        ClientPayload::Query(Query::RemoveUserFile {
            path: host.a.root.join("visible.txt"),
        }),
    ));
    denied(host.request(
        member.clone(),
        ClientPayload::Query(Query::BeginUpload {
            session_id: "b".into(),
            name: "notes.txt".into(),
            size: 1,
        }),
    ));
    let ServerEvent::SessionStatusReplaced(status) = host
        .event(|e| {
            matches!(&e.event, ServerEvent::SessionStatusReplaced(s) if s.session_id == "a")
                && e.request_id.is_some()
        })
        .event
    else {
        panic!("session status")
    };
    let QueryResponse::SavedAttachment(path) = host.query(
        member.clone(),
        Query::SaveAttachment {
            dir: status.attachments_dir,
            bytes: b"A".to_vec(),
            ext: "txt".into(),
        },
    ) else {
        panic!("saved attachment")
    };
    assert_eq!(
        host.command(
            member.clone(),
            Command::SendTurn {
                session_id: "a".into(),
                text: "attachment".into(),
                attachment_paths: vec![path]
            },
        ),
        CommandResponse::Unit
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            host.b.root.join("private.txt"),
            host.a.root.join("escape.txt"),
        )
        .unwrap();
        denied(host.request(
            member.clone(),
            ClientPayload::Query(Query::ReadFileBytes {
                path: host.a.root.join("escape.txt"),
                max_bytes: None,
            }),
        ));
    }
    host.subscribe(Principal::Full, status_topic("b"));
    host.command(
        Principal::Full,
        Command::NewTerminal {
            session_id: "b".into(),
        },
    );
    let ServerEvent::SessionStatusReplaced(status) = host
        .event(|e| matches!(&e.event, ServerEvent::SessionStatusReplaced(s) if s.session_id == "b" && !s.terminals.is_empty()))
        .event
    else {
        unreachable!()
    };
    let terminal_id = status.terminals[0].id;
    denied(host.request(
        member.clone(),
        ClientPayload::Command(Command::TerminalInput {
            terminal_id,
            bytes: b"echo forbidden\n".to_vec(),
        }),
    ));
    denied(host.request(
        member.clone(),
        ClientPayload::Subscribe(Subscription::new(Topic::Terminal { terminal_id })),
    ));
    denied(host.request(
        member,
        ClientPayload::Command(Command::ActivateTerminal {
            session_id: "a".into(),
            terminal_id,
        }),
    ));
    host.finish();
}

#[test]
fn space_drafts_are_bound_to_workspace_and_device_and_search_filters_before_limit() {
    let mut host = SpaceHost::new();
    let (one, two) = (host.member("one"), host.member("two"));
    let mut both = one.clone();
    if let Principal::Space { project_ids, .. } = &mut both {
        project_ids.push(host.b.id.clone());
    }
    for p in [both, one.clone()] {
        denied(host.request(
            p,
            ClientPayload::Command(Command::StartDraft {
                project_id: host.a.id.clone(),
                cwd: host.b.root.clone(),
            }),
        ));
    }
    let a = host.draft(one.clone(), host.a.clone(), host.a.root.clone());
    assert_eq!(
        host.draft(one.clone(), host.a.clone(), host.a.root.clone()),
        a
    );
    assert_ne!(host.draft(two, host.a.clone(), host.a.root.clone()), a);
    host.subscribe(one.clone(), status_topic(&a));
    let QueryResponse::SessionContentHits(owner_hits) = host.query(
        Principal::Full,
        Query::SearchSessionContent {
            query: "needle".into(),
            limit: 1,
        },
    ) else {
        panic!("owner search")
    };
    assert_eq!(owner_hits.hits[0].session_id, "b");
    let QueryResponse::SessionContentHits(hits) = host.query(
        one.clone(),
        Query::SearchSessionContent {
            query: "needle".into(),
            limit: 1,
        },
    ) else {
        panic!("space search")
    };
    assert_eq!(
        (hits.hits.len(), hits.hits[0].session_id.as_str()),
        (1, "a")
    );
    let QueryResponse::ArchivedSessions(archived) =
        host.query(one.clone(), Query::ArchivedSessions)
    else {
        panic!("archive query")
    };
    assert_eq!(
        archived
            .sessions
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["archived-a"]
    );
    let CommandResponse::SessionId(Some(fork)) = host.command(
        one.clone(),
        Command::ForkThread {
            id: "a".into(),
            at: None,
        },
    ) else {
        panic!("fork response")
    };
    host.subscribe(one.clone(), status_topic(&fork));
    host.subscribe(one, session_topic(&fork));
    host.event(|e| e.request_id.is_some() && e.topic == status_topic(&fork));
    let ServerEvent::SessionSnapshot { records, .. } = host
        .event(|e| e.request_id.is_some() && e.topic == session_topic(&fork))
        .event
    else {
        panic!("fork history snapshot")
    };
    assert!(records.iter().any(|r| matches!(&r.event, AgentEvent::ItemCompleted(agent::ThreadItem { content: ItemContent::UserMessage { text, .. }, .. }) if text == "needle")));
    host.finish();
}

#[test]
fn space_turns_keep_the_sending_author_through_provider_delivery_and_queueing() {
    let mut host = SpaceHost::new();
    host.subscribe(Principal::Full, session_topic("a"));
    host.subscribe(Principal::Full, status_topic("a"));
    for (device, text) in [("one", "first"), ("two", "queued")] {
        let member = host.member(device);
        host.command(member, cmd::send("a", text));
        if text == "first" {
            host.start_next_turn("first");
        }
    }
    host.query(Principal::Full, Query::Ping);
    host.provider
        .events
        .send_blocking(ev::turn_done("first"))
        .unwrap();
    let SessionCommand::SendTurn { delivery_id, .. } =
        crate::app::next_command_blocking(&host.provider.commands).unwrap()
    else {
        panic!("queued send command")
    };
    host.provider
        .events
        .send_blocking(AgentEvent::TurnAccepted { delivery_id })
        .unwrap();
    host.event(|e| matches!(&e.event, ServerEvent::SessionEvent(r) if matches!(&r.event, AgentEvent::ItemCompleted(agent::ThreadItem { content: ItemContent::UserMessage { text, .. }, .. }) if text == "queued")));
    let records = host.finish();
    for (text, device) in [("first", "one"), ("queued", "two")] {
        let record = records.iter().find(|r| matches!(&r.event, AgentEvent::ItemCompleted(agent::ThreadItem { content: ItemContent::UserMessage { text: actual, .. }, .. }) if actual == text)).unwrap();
        assert_eq!(
            record.author,
            Some(Author {
                device_id: device.into(),
                name: format!("Member {device}")
            })
        );
    }
}

fn refused_by_policy(reply: HostMessage) {
    match reply {
        HostMessage::Ack {
            result: Err(error), ..
        } => assert_eq!(error.code, "space_policy", "{error:?}"),
        reply => panic!("expected the space's policy to refuse: {reply:?}"),
    }
}

#[test]
fn space_policy_refuses_what_it_withholds() {
    let mut host = SpaceHost::new();
    host.subscribe(Principal::Full, session_topic("a"));
    let policy = SpacePolicy {
        agents: AgentScope::Only(vec![
            AgentGrant {
                profile_id: "codex".into(),
                models: ModelGrant::Every,
                acp_agents: Vec::new(),
            },
            AgentGrant {
                profile_id: "shared-profile".into(),
                models: ModelGrant::Only(vec!["team-model".into()]),
                acp_agents: Vec::new(),
            },
        ]),
        approval: SpaceApproval::NoUnrestricted,
        ..SpacePolicy::new_space()
    };
    let member = host.member_under("one", 1, policy);
    let model =
        |provider, m: &str, profile: Option<&str>| cmd::set_model("a", provider, Some(m), profile);
    let permission = |value: &str| cmd::set_option("a", "permissions", Some(value.into()));
    for refused in [
        model(ProviderKind::Codex, "other-model", Some("shared-profile")),
        model(ProviderKind::ClaudeCode, "sonnet", None),
        permission("full_access"),
        Command::NewTerminal {
            session_id: "a".into(),
        },
        Command::RunGitAction {
            session_id: "a".into(),
            action: tcode_core::git::GitAction::Push,
            message: None,
            included: None,
            feature_branch: None,
        },
    ] {
        refused_by_policy(host.request(member.clone(), ClientPayload::Command(refused)));
    }
    host.command(
        member.clone(),
        model(ProviderKind::Codex, "team-model", Some("shared-profile")),
    );
    host.command(member.clone(), permission("auto_review"));
    for model in ["other-model", "team-model"] {
        host.command(
            Principal::Full,
            cmd::patch(tcode_core::settings::SettingsPatch::TitleGeneration(Some(
                tcode_core::settings::TitleGenerationSettings {
                    provider: ProviderKind::Codex,
                    model: model.into(),
                    profile_id: Some("shared-profile".into()),
                },
            ))),
        );
        let title = Command::RegenerateSessionTitle {
            session_id: "a".into(),
        };
        if model == "other-model" {
            refused_by_policy(host.request(member.clone(), ClientPayload::Command(title)));
        } else {
            host.command(member.clone(), title);
        }
    }
    host.command(Principal::Full, permission("full_access"));
    refused_by_policy(host.request(member, ClientPayload::Command(cmd::send("a", "hello"))));
    host.finish();
}

#[test]
fn a_queued_message_waits_for_its_space_to_allow_the_thread() {
    let mut host = SpaceHost::new();
    host.subscribe(Principal::Full, session_topic("a"));
    host.subscribe(Principal::Full, status_topic("a"));
    let open = SpacePolicy::unrestricted();
    let reviewed = SpacePolicy {
        approval: SpaceApproval::ReviewedOnly,
        ..SpacePolicy::unrestricted()
    };
    host.command(
        host.member_under("one", 1, open.clone()),
        cmd::send("a", "first"),
    );
    assert_eq!(host.start_next_turn("first"), "first");
    host.command(
        host.member_under("two", 1, open.clone()),
        cmd::send("a", "queued"),
    );
    host.query(host.member_under("three", 2, reviewed.clone()), Query::Ping);
    host.provider
        .events
        .send_blocking(ev::turn_done("first"))
        .unwrap();
    let ServerEvent::SessionStatusReplaced(status) = host
        .event(|e| matches!(&e.event, ServerEvent::SessionStatusReplaced(s) if s.running_turn.is_none() && s.queued_messages.len() == 1 && s.queued_messages[0].space_held))
        .event
    else {
        unreachable!()
    };
    refused_by_policy(host.request(
        host.member_under("two", 2, reviewed),
        ClientPayload::Command(Command::SteerQueued {
            session_id: "a".into(),
            id: status.queued_messages[0].id,
        }),
    ));
    assert!(
        !std::iter::from_fn(|| host.provider.commands.try_recv().ok())
            .any(|c| matches!(c, SessionCommand::SendTurn { .. })),
        "a held message must not be sent"
    );
    host.query(host.member_under("three", 3, open), Query::Ping);
    let SessionCommand::SendTurn { text, .. } =
        crate::app::next_command_blocking(&host.provider.commands).unwrap()
    else {
        panic!("the held message goes once allowed")
    };
    assert!(text.contains("queued"), "{text}");
    host.finish();
}

#[test]
fn a_reviewed_only_space_declines_what_its_members_turns_ask() {
    let mut host = SpaceHost::new();
    host.subscribe(Principal::Full, session_topic("a"));
    let member = host.member_under(
        "one",
        1,
        SpacePolicy {
            approval: SpaceApproval::ReviewedOnly,
            ..SpacePolicy::unrestricted()
        },
    );
    host.command(
        member.clone(),
        cmd::set_option("a", "permissions", Some("auto_review".into())),
    );
    host.command(member, cmd::send("a", "go"));
    host.start_next_turn("turn");
    let request = |id: &str, kind| {
        AgentEvent::ApprovalRequested(agent::ApprovalRequest {
            id: id.into(),
            turn_id: Some("turn".into()),
            parent_item_id: None,
            kind,
            reason: None,
            blocked_path: None,
            options: vec![
                agent::ApprovalOption {
                    id: "allow".into(),
                    label: "Allow".into(),
                    kind: agent::ApprovalOptionKind::AllowOnce,
                },
                agent::ApprovalOption {
                    id: "deny".into(),
                    label: "Deny".into(),
                    kind: agent::ApprovalOptionKind::RejectOnce,
                },
            ],
        })
    };
    for event in [
        request(
            "plan",
            agent::ApprovalKind::Plan {
                item_id: "plan-item".into(),
                markdown: "plan".into(),
            },
        ),
        request(
            "command",
            agent::ApprovalKind::ExecCommand {
                command: "rm -rf build".into(),
                cwd: None,
                description: None,
            },
        ),
    ] {
        host.provider.events.send_blocking(event).unwrap();
    }
    let answer = crate::app::next_command_blocking(&host.provider.commands).unwrap();
    assert!(
        matches!(&answer, SessionCommand::RespondApproval { request_id, decision: agent::ApprovalDecision::Option(o) } if request_id == "command" && o == "deny"),
        "{answer:?}"
    );
    host.finish();
}

#[test]
fn a_members_draft_starts_on_what_the_space_allows() {
    let mut host = SpaceHost::new();
    let member = host.member_under(
        "one",
        1,
        SpacePolicy {
            agents: AgentScope::Only(vec![AgentGrant {
                profile_id: "shared-profile".into(),
                models: ModelGrant::Only(vec!["team-model".into()]),
                acp_agents: Vec::new(),
            }]),
            approval: SpaceApproval::ReviewedOnly,
            ..SpacePolicy::new_space()
        },
    );
    let project = host.a.clone();
    let draft = host.draft(member.clone(), project.clone(), project.root);
    host.command(member, cmd::send(&draft, "hello"));
    host.finish();
}

#[test]
fn unavailable_accounts_refuse_input_and_retain_pending_turns() {
    use tcode_core::settings::ProfileSettingsPatch;
    for (profile_id, deleted) in [
        ("codex", false),
        ("shared-profile", false),
        ("shared-profile", true),
    ] {
        for running in [false, true] {
            let mut host = SpaceHost::new();
            host.subscribe(Principal::Full, session_topic("a"));
            host.subscribe(Principal::Full, status_topic("a"));
            if profile_id == "shared-profile" {
                host.command(
                    Principal::Full,
                    cmd::set_model(
                        "a",
                        ProviderKind::Codex,
                        Some("team-model"),
                        Some(profile_id),
                    ),
                );
            }
            let toggle = |enabled| Command::UpdateProfileSettings {
                profile_id: profile_id.into(),
                patch: if running {
                    ProfileSettingsPatch::SetHarnessEnabled { enabled }
                } else {
                    ProfileSettingsPatch::SetEnabled { enabled }
                },
            };
            if running {
                host.command(Principal::Full, cmd::send("a", "first"));
                assert_eq!(host.start_next_turn("first"), "first");
                host.command(Principal::Full, cmd::send("a", "queued"));
            }
            host.command(
                Principal::Full,
                if deleted {
                    Command::DeleteProfile {
                        profile_id: profile_id.into(),
                    }
                } else {
                    toggle(false)
                },
            );
            let expected = if deleted {
                "unknown_profile"
            } else {
                "provider_disabled"
            };
            for command in [cmd::send("a", "refused"), cmd::steer("a", "refused steer")] {
                let refused = host.request(Principal::Full, ClientPayload::Command(command));
                assert!(
                    matches!(refused, HostMessage::Ack { result: Err(ref e), .. } if e.code == expected),
                    "{refused:?}"
                );
            }
            if running {
                host.command(
                    Principal::Full,
                    Command::Interrupt {
                        session_id: "a".into(),
                    },
                );
                assert!(matches!(
                    crate::app::next_command_blocking(&host.provider.commands).unwrap(),
                    SessionCommand::Interrupt
                ));
                host.provider
                    .events
                    .send_blocking(ev::turn_done("first"))
                    .unwrap();
                host.event(|e| matches!(&e.event, ServerEvent::SessionStatusReplaced(s) if s.running_turn.is_none() && s.queued_messages.len() == 1));
                assert!(
                    !std::iter::from_fn(|| host.provider.commands.try_recv().ok()).any(
                        |c| matches!(
                            c,
                            SessionCommand::SendTurn { .. } | SessionCommand::Steer { .. }
                        )
                    )
                );
            }
            if !deleted {
                host.command(Principal::Full, toggle(true));
                if !running {
                    host.command(Principal::Full, cmd::send("a", "resumed"));
                }
                assert_eq!(
                    host.start_next_turn("resumed"),
                    if running { "queued" } else { "resumed" }
                );
            }
            host.finish();
        }
    }
}

use super::tests::{PipeHost, next_event};
use super::*;
use agent::test_support::ev;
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

struct SpaceFixture {
    pipe: PipeHost,
    a: Project,
    b: Project,
    home: PathBuf,
    provider: crate::app::ScriptedProvider,
}

impl SpaceFixture {
    fn new() -> Self {
        let provider = crate::app::scripted_provider(ProviderKind::Codex);
        let mut projects = None;
        let pipe = PipeHost::with_services("spaces", |root| {
            let (a, b) = (
                Project::from_root(root.join("A")),
                Project::from_root(root.join("B")),
            );
            projects = Some((a.clone(), b.clone(), root.join("home")));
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
                meta.resume_cursor =
                    Some(agent::ResumeCursor(serde_json::json!({"thread_id": id})));
                mutations.push(Mutation::upsert_meta(meta));
                mutations.push(
                    Mutation::append_event(
                        id,
                        updated_at,
                        &ev::user(&format!("user-{id}"), "needle"),
                    )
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
                        ev::model_spec("native-default", true),
                        ev::model_spec("native-other", false),
                    ],
                )
                .unwrap();
            let services = HostServices {
                ai_title_generation: false,
                provider_launcher: provider.launcher.clone(),
                user_directories: tcode_services::user_files::UserDirectories {
                    home: Some(root.join("home")),
                    documents: None,
                },
                ..HostServices::default()
            };
            (store, services)
        });
        let (a, b, home) = projects.unwrap();
        Self {
            a,
            b,
            home,
            pipe,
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

    fn start_next_turn(&self, turn_id: &str) -> String {
        let (delivery_id, text) = crate::app::extract!(
            crate::app::next_command_blocking(&self.provider.commands).unwrap(),
            SessionCommand::SendTurn { delivery_id, text, .. } => (delivery_id, text)
        );
        self.provider
            .events
            .send_blocking(AgentEvent::TurnAccepted { delivery_id })
            .unwrap();
        self.provider
            .events
            .send_blocking(ev::turn_started(turn_id))
            .unwrap();
        let turn = turn_id.to_owned();
        self.pipe.next(|e| matches!(e, ServerEvent::SessionEvent(r) if matches!(&r.event, AgentEvent::TurnStarted { turn_id } if *turn_id == turn)));
        text
    }

    fn draft(&self, principal: Principal, project: Project, cwd: PathBuf) -> String {
        crate::app::extract!(
            self.pipe
                .cmd_as(
                    principal,
                    Command::StartDraft {
                        project_id: project.id,
                        cwd,
                    },
                )
                .unwrap(),
            CommandResponse::SessionId(Some(id)) => id
        )
    }

    fn finish(self) -> Vec<tcode_core::session::StoredEvent> {
        self.pipe.cmd(Command::ShutdownAllAndFlush);
        let root = self.pipe.store.root().clone();
        let dir = self.pipe.shutdown();
        let reopened = SessionStore::open_at(root).unwrap();
        let records = reopened.read_events("a").unwrap();
        reopened.close().unwrap();
        drop(dir);
        records
    }
}

fn denied<T: std::fmt::Debug>(reply: Result<T, ProtocolError>) {
    let error = reply.expect_err("expected refusal");
    assert_eq!(error.code, "out_of_scope");
    assert!(!error.message.contains('/'));
}

fn refused_by_policy<T: std::fmt::Debug>(reply: Result<T, ProtocolError>) {
    assert_eq!(
        reply
            .expect_err("expected the space's policy to refuse")
            .code,
        "space_policy"
    );
}

#[test]
fn a_space_members_scope_carries_the_hosts_home() {
    let host = SpaceFixture::new();
    let (member_link, member_events) = host.pipe.attach(host.member("one"));
    member_link
        .subscribe(Subscription::new(Topic::Scope))
        .unwrap();
    let scope = next_event(&member_events, |e| {
        e.topic == Topic::Scope && e.request_id.is_some()
    });
    let home = crate::app::extract!(
        scope.event,
        ServerEvent::ScopeSnapshot { scope: Scope::Space { .. }, home, .. } => home
    );
    assert_eq!(home, Some(host.home));
}

#[test]
fn space_index_and_scope_project_only_the_members_projects() {
    let host = SpaceFixture::new();
    let member = host.member("one");
    let topic = Topic::SpaceIndex {
        space_id: "space-a".into(),
    };
    let (member_link, member_events) = host.pipe.attach(member.clone());
    member_link
        .subscribe(Subscription::new(topic.clone()))
        .unwrap();
    let (projects, sessions, summary) = crate::app::extract!(
        next_event(&member_events, |e| e.topic == topic && e.request_id.is_some()).event,
        ServerEvent::IndexSnapshot(IndexSnapshot { projects, sessions, summary }) => (projects, sessions, summary)
    );
    assert_eq!(projects, std::slice::from_ref(&host.a));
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

    member_link
        .subscribe(Subscription::new(Topic::Scope))
        .unwrap();
    let scope = next_event(&member_events, |e| {
        e.topic == Topic::Scope && e.request_id.is_some()
    });
    let (projects, providers) = crate::app::extract!(
        &scope.event,
        ServerEvent::ScopeSnapshot { scope: Scope::Space { projects, providers, .. }, .. } => (projects, providers)
    );
    assert_eq!(projects, std::slice::from_ref(&host.a));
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
    host.pipe.query_as(stale.clone(), Query::Ping).unwrap();
    if let Principal::Space {
        policy_revision, ..
    } = &mut stale
    {
        *policy_revision = 2;
    }
    let (stale_link, _) = host.pipe.attach(stale);
    stale_link
        .unsubscribe(Subscription::new(status_topic("b")))
        .unwrap();
    stale_link.close();
    host.pipe.cmd(Command::RenameSession {
        session_id: "b".into(),
        title: "Private B".into(),
    });
    let extra = host.b.root.join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    host.pipe.cmd(cmd::create_project(extra));
    smol::block_on(member_link.query(Query::Ping)).unwrap();
    assert!(member_events.is_empty());
    let b = host.draft(Principal::Full, host.b.clone(), host.b.root.clone());
    let far_future = tcode_protocol::TurnDue::AtUnixSecs(u64::from(u32::MAX));
    host.pipe.cmd(cmd::schedule(&b, "later B", far_future));
    smol::block_on(member_link.query(Query::Ping)).unwrap();
    assert!(member_events.is_empty());
    let a = host.draft(member.clone(), host.a.clone(), host.a.root.clone());
    host.pipe
        .cmd_as(member, cmd::schedule(&a, "later A", far_future))
        .unwrap();
    let added = next_event(&member_events, |e| {
        e.topic == topic && matches!(&e.event, ServerEvent::IndexUpsertSession(m) if m.id == a)
    });
    assert!(added.request_id.is_none());
    smol::block_on(member_link.query(Query::Ping)).unwrap();
    while member_events.try_recv().is_ok() {}
    host.pipe.cmd(cmd::archive("b"));
    smol::block_on(member_link.query(Query::Ping)).unwrap();
    assert!(member_events.is_empty());
    let mut revision = summary.archived_revision;
    for (command, count) in [
        (cmd::archive("a"), 2),
        (
            Command::UnarchiveSession {
                session_id: "a".into(),
            },
            1,
        ),
        (cmd::archive("a"), 2),
    ] {
        while member_events.try_recv().is_ok() {}
        host.pipe.cmd(command);
        let project_id = host.a.id.clone();
        let summary = crate::app::extract!(
            next_event(&member_events, |e| e.topic == topic && matches!(&e.event, ServerEvent::IndexSummaryReplaced(s) if s.archived_counts.get(&project_id) == Some(&count))).event,
            ServerEvent::IndexSummaryReplaced(summary) => summary
        );
        assert!(summary.archived_revision > revision);
        revision = summary.archived_revision;
        let archive = crate::app::extract!(
            host.pipe.query_as(host.member("one"), Query::ArchivedSessions).unwrap(),
            QueryResponse::ArchivedSessions(archive) => archive
        );
        assert_eq!(archive.revision, revision);
    }
    member_link
        .unsubscribe(Subscription::new(topic.clone()))
        .unwrap();
    member_link
        .subscribe(Subscription::new(topic.clone()))
        .unwrap();
    let index = crate::app::extract!(
        next_event(&member_events, |e| e.topic == topic && e.request_id.is_some()).event,
        ServerEvent::IndexSnapshot(index) => index
    );
    assert!(index.summary.archived_revision >= revision && index.projects == [host.a.clone()]);
    host.finish();
}

#[test]
fn space_refuses_foreign_sessions_paths_terminals_and_host_subscriptions() {
    let host = SpaceFixture::new();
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
        cmd::send("b", "forged"),
    ] {
        denied(host.pipe.cmd_as(member.clone(), command));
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
        Topic::SpeechModel,
        Topic::Dictation {
            dictation_id: "theirs".into(),
        },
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
        denied(host.pipe.sub_as(member.clone(), topic));
    }
    for query in [
        Query::ReadFileBytes {
            path: host.b.root.join("private.txt"),
            max_bytes: None,
        },
        Query::ReadItemOutput {
            session_id: "a".into(),
            item_id: "foreign-tool".into(),
        },
        Query::ReadItemImage {
            session_id: "a".into(),
            item_id: "foreign-tool".into(),
            image_index: 0,
            max_bytes: None,
        },
        Query::ReadItemImage {
            session_id: "b".into(),
            item_id: "foreign-tool".into(),
            image_index: 0,
            max_bytes: None,
        },
        Query::RemoveUserFile {
            path: host.a.root.join("visible.txt"),
        },
        Query::BeginUpload {
            session_id: "b".into(),
            name: "notes.txt".into(),
            size: 1,
        },
    ] {
        denied(host.pipe.query_as(member.clone(), query));
    }
    assert_eq!(
        host.pipe
            .query_as(
                member.clone(),
                Query::ReadFileBytes {
                    path: host.a.root.join("visible.txt"),
                    max_bytes: None
                }
            )
            .unwrap(),
        QueryResponse::FileBytes(b"A".to_vec())
    );
    let (member_link, member_events) = host.pipe.attach(member.clone());
    member_link
        .subscribe(Subscription::new(status_topic("a")))
        .unwrap();
    smol::block_on(member_link.query(Query::Ping)).unwrap();
    denied(host.pipe.cmd_as(
        member.clone(),
        Command::SendTurn {
            session_id: "a".into(),
            text: "attachment".into(),
            attachment_paths: vec![host.a.root.join("visible.txt")],
        },
    ));
    let ServerEvent::SessionStatusReplaced(status) = next_event(&member_events, |e| {
        matches!(&e.event, ServerEvent::SessionStatusReplaced(s) if s.session_id == "a")
            && e.request_id.is_some()
    })
    .event
    else {
        panic!("session status")
    };
    let QueryResponse::SavedAttachment(path) = host
        .pipe
        .query_as(
            member.clone(),
            Query::SaveAttachment {
                dir: status.attachments_dir,
                bytes: b"A".to_vec(),
                ext: "txt".into(),
            },
        )
        .unwrap()
    else {
        panic!("saved attachment")
    };
    assert_eq!(
        host.pipe
            .cmd_as(
                member.clone(),
                Command::SendTurn {
                    session_id: "a".into(),
                    text: "attachment".into(),
                    attachment_paths: vec![path]
                },
            )
            .unwrap(),
        CommandResponse::Unit
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            host.b.root.join("private.txt"),
            host.a.root.join("escape.txt"),
        )
        .unwrap();
        denied(host.pipe.query_as(
            member.clone(),
            Query::ReadFileBytes {
                path: host.a.root.join("escape.txt"),
                max_bytes: None,
            },
        ));
    }
    host.pipe.sub(status_topic("b"));
    host.pipe.cmd(Command::NewTerminal {
        session_id: "b".into(),
    });
    let ServerEvent::SessionStatusReplaced(status) = host
        .pipe
        .next(|e| matches!(e, ServerEvent::SessionStatusReplaced(s) if s.session_id == "b" && !s.terminals.is_empty()))
    else {
        unreachable!()
    };
    let terminal_id = status.terminals[0].id;
    denied(host.pipe.cmd_as(
        member.clone(),
        Command::TerminalInput {
            terminal_id,
            bytes: b"echo forbidden\n".to_vec(),
        },
    ));
    denied(
        host.pipe
            .sub_as(member.clone(), Topic::Terminal { terminal_id }),
    );
    denied(host.pipe.cmd_as(
        member,
        Command::ActivateTerminal {
            session_id: "a".into(),
            terminal_id,
        },
    ));
    host.finish();
}

#[test]
fn space_drafts_are_bound_to_workspace_and_device_and_search_filters_before_limit() {
    let host = SpaceFixture::new();
    let (one, two) = (host.member("one"), host.member("two"));
    let mut both = one.clone();
    if let Principal::Space { project_ids, .. } = &mut both {
        project_ids.push(host.b.id.clone());
    }
    for p in [both, one.clone()] {
        denied(host.pipe.cmd_as(
            p,
            Command::StartDraft {
                project_id: host.a.id.clone(),
                cwd: host.b.root.clone(),
            },
        ));
    }
    let a = host.draft(one.clone(), host.a.clone(), host.a.root.clone());
    assert_eq!(
        host.draft(one.clone(), host.a.clone(), host.a.root.clone()),
        a
    );
    assert_ne!(host.draft(two, host.a.clone(), host.a.root.clone()), a);
    host.pipe.sub_as(one.clone(), status_topic(&a)).unwrap();
    let QueryResponse::SessionContentHits(owner_hits) = host
        .pipe
        .query(Query::SearchSessionContent {
            query: "needle".into(),
            limit: 1,
        })
        .unwrap()
    else {
        panic!("owner search")
    };
    assert_eq!(owner_hits.hits[0].session_id, "b");
    let QueryResponse::SessionContentHits(hits) = host
        .pipe
        .query_as(
            one.clone(),
            Query::SearchSessionContent {
                query: "needle".into(),
                limit: 1,
            },
        )
        .unwrap()
    else {
        panic!("space search")
    };
    assert_eq!(
        (hits.hits.len(), hits.hits[0].session_id.as_str()),
        (1, "a")
    );
    let QueryResponse::ArchivedSessions(archived) = host
        .pipe
        .query_as(one.clone(), Query::ArchivedSessions)
        .unwrap()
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
    let CommandResponse::SessionId(Some(fork)) = host
        .pipe
        .cmd_as(
            one.clone(),
            Command::ForkThread {
                id: "a".into(),
                at: None,
            },
        )
        .unwrap()
    else {
        panic!("fork response")
    };
    let (member_link, member_events) = host.pipe.attach(one);
    member_link
        .subscribe(Subscription::new(status_topic(&fork)))
        .unwrap();
    member_link
        .subscribe(Subscription::new(session_topic(&fork)))
        .unwrap();
    next_event(&member_events, |e| {
        e.request_id.is_some() && e.topic == status_topic(&fork)
    });
    let ServerEvent::SessionSnapshot { records, .. } = next_event(&member_events, |e| {
        e.request_id.is_some() && e.topic == session_topic(&fork)
    })
    .event
    else {
        panic!("fork history snapshot")
    };
    assert!(records.iter().any(|r| matches!(&r.event, AgentEvent::ItemCompleted(agent::ThreadItem { content: ItemContent::UserMessage { text, .. }, .. }) if text == "needle")));
    host.finish();
}

#[test]
fn space_turns_keep_the_sending_author_through_provider_delivery_and_queueing() {
    let host = SpaceFixture::new();
    host.pipe.sub(session_topic("a"));
    host.pipe.sub(status_topic("a"));
    for (device, text) in [("one", "first"), ("two", "queued")] {
        host.pipe
            .cmd_as(host.member(device), cmd::send("a", text))
            .unwrap();
        if text == "first" {
            host.start_next_turn("first");
        }
    }
    host.pipe.query(Query::Ping).unwrap();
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
    host.pipe.next(|e| matches!(e, ServerEvent::SessionEvent(r) if matches!(&r.event, AgentEvent::ItemCompleted(agent::ThreadItem { content: ItemContent::UserMessage { text, .. }, .. }) if text == "queued")));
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

#[test]
fn space_policy_refuses_what_it_withholds() {
    let host = SpaceFixture::new();
    host.pipe.sub(session_topic("a"));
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
        refused_by_policy(host.pipe.cmd_as(member.clone(), refused));
    }
    assert_eq!(
        host.pipe
            .cmd_as(
                member.clone(),
                cmd::set_model(
                    "a",
                    ProviderKind::Codex,
                    Some("team-model"),
                    Some("shared-profile")
                )
            )
            .unwrap(),
        CommandResponse::Unit
    );
    host.pipe
        .cmd_as(member.clone(), permission("auto_review"))
        .unwrap();
    for model in ["other-model", "team-model"] {
        host.pipe.cmd(cmd::patch(
            tcode_core::settings::SettingsPatch::TitleGeneration(Some(
                tcode_core::settings::TitleGenerationSettings {
                    provider: ProviderKind::Codex,
                    model: model.into(),
                    profile_id: Some("shared-profile".into()),
                },
            )),
        ));
        let title = Command::RegenerateSessionTitle {
            session_id: "a".into(),
        };
        if model == "other-model" {
            refused_by_policy(host.pipe.cmd_as(member.clone(), title));
        } else {
            host.pipe.cmd_as(member.clone(), title).unwrap();
        }
    }
    host.pipe.cmd(permission("full_access"));
    refused_by_policy(host.pipe.cmd_as(member, cmd::send("a", "hello")));
    host.finish();
}

#[test]
fn a_queued_message_waits_for_its_space_to_allow_the_thread() {
    let host = SpaceFixture::new();
    host.pipe.sub(session_topic("a"));
    host.pipe.sub(status_topic("a"));
    let open = SpacePolicy::unrestricted();
    let reviewed = SpacePolicy {
        approval: SpaceApproval::ReviewedOnly,
        ..SpacePolicy::unrestricted()
    };
    host.pipe
        .cmd_as(
            host.member_under("one", 1, open.clone()),
            cmd::send("a", "first"),
        )
        .unwrap();
    assert_eq!(host.start_next_turn("first"), "first");
    host.pipe
        .cmd_as(
            host.member_under("two", 1, open.clone()),
            cmd::send("a", "queued"),
        )
        .unwrap();
    host.pipe
        .query_as(host.member_under("three", 2, reviewed.clone()), Query::Ping)
        .unwrap();
    host.provider
        .events
        .send_blocking(ev::turn_done("first"))
        .unwrap();
    let ServerEvent::SessionStatusReplaced(status) = host
        .pipe
        .next(|e| matches!(e, ServerEvent::SessionStatusReplaced(s) if s.running_turn.is_none() && s.queued_messages.len() == 1 && s.queued_messages[0].space_held))
    else {
        unreachable!()
    };
    refused_by_policy(host.pipe.cmd_as(
        host.member_under("two", 2, reviewed),
        cmd::steer_queued("a", status.queued_messages[0].id),
    ));
    assert!(
        !std::iter::from_fn(|| host.provider.commands.try_recv().ok())
            .any(|c| matches!(c, SessionCommand::SendTurn { .. })),
        "a held message must not be sent"
    );
    host.pipe
        .query_as(host.member_under("three", 3, open), Query::Ping)
        .unwrap();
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
    let host = SpaceFixture::new();
    host.pipe.sub(session_topic("a"));
    let member = host.member_under(
        "one",
        1,
        SpacePolicy {
            approval: SpaceApproval::ReviewedOnly,
            ..SpacePolicy::unrestricted()
        },
    );
    host.pipe
        .cmd_as(
            member.clone(),
            cmd::set_option("a", "permissions", Some("auto_review".into())),
        )
        .unwrap();
    host.pipe.cmd_as(member, cmd::send("a", "go")).unwrap();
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
                agent::ApprovalOption::new("allow", "Allow", agent::ApprovalOptionKind::AllowOnce),
                agent::ApprovalOption::new("deny", "Deny", agent::ApprovalOptionKind::RejectOnce),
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
    let host = SpaceFixture::new();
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
    host.pipe
        .cmd_as(member, cmd::send(&draft, "hello"))
        .unwrap();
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
            let host = SpaceFixture::new();
            host.pipe.sub(session_topic("a"));
            host.pipe.sub(status_topic("a"));
            if profile_id == "shared-profile" {
                host.pipe.cmd(cmd::set_model(
                    "a",
                    ProviderKind::Codex,
                    Some("team-model"),
                    Some(profile_id),
                ));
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
                host.pipe.cmd(cmd::send("a", "first"));
                assert_eq!(host.start_next_turn("first"), "first");
                host.pipe.cmd(cmd::send("a", "queued"));
            }
            host.pipe.cmd(if deleted {
                Command::DeleteProfile {
                    profile_id: profile_id.into(),
                }
            } else {
                toggle(false)
            });
            let expected = if deleted {
                "unknown_profile"
            } else {
                "provider_disabled"
            };
            for command in [cmd::send("a", "refused"), cmd::steer("a", "refused steer")] {
                let err = host
                    .pipe
                    .cmd_as(Principal::Full, command)
                    .expect_err("refused");
                assert_eq!(err.code, expected, "{err:?}");
            }
            if running {
                host.pipe.cmd(cmd::interrupt("a"));
                assert!(matches!(
                    crate::app::next_command_blocking(&host.provider.commands).unwrap(),
                    SessionCommand::Interrupt
                ));
                host.provider
                    .events
                    .send_blocking(ev::turn_done("first"))
                    .unwrap();
                host.pipe.next(|e| matches!(e, ServerEvent::SessionStatusReplaced(s) if s.running_turn.is_none() && s.queued_messages.len() == 1));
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
                host.pipe.cmd(toggle(true));
                if !running {
                    host.pipe.cmd(cmd::send("a", "resumed"));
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

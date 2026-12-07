use crate::app::test_support::*;
use crate::app::{Runtime, ScriptedProvider, scripted_provider};
use agent::test_support::ev;
use agent::{AgentError, ProviderKind, SessionCommand};
use std::path::PathBuf;
use std::sync::Arc;
use tcode_core::project::{Project, SessionMeta};
use tcode_protocol::{
    ClientPayload, Command, CommandResponse, EventEnvelope, HostMessage, ProtocolError,
    RuntimeError, RuntimeNotification, ServerEvent, Subscription, Topic,
};

use super::{ProviderLaunchFuture, ProviderLauncher};

fn acked(
    state: &TestEntity,
    cx: &mut TestAppContext,
    id: u64,
    command: Command,
) -> (Result<CommandResponse, ProtocolError>, Vec<HostMessage>) {
    state.dispatch_command(cx, id, command);
    cx.run_until_sent(|m| match m {
        HostMessage::Ack { id: acked, result } if *acked == id => Some(result.clone()),
        _ => None,
    })
}

#[test]
fn set_project_icon_saves_replaces_and_resets_the_managed_override() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-project-icon");
    let project = Project::from_root(store.root().join("project"));
    std::fs::create_dir_all(&project.root).unwrap();
    store.upsert_project(&project).unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.subscribe(cx, Topic::Index);
    cx.drain_outgoing();
    let source = project.root.join("logo.png");
    std::fs::write(
        &source,
        include_bytes!("../../../../assets/icons/app/tcode.png"),
    )
    .unwrap();
    let png = tcode_services::project_icons::thumbnail(&source).unwrap();
    let icons = store.root().join("project-icons");
    let stored = || store.read_file().unwrap().projects[0].icon_path.clone();
    let upserts = |sent: &[HostMessage]| -> Vec<Option<PathBuf>> {
        sent.iter()
            .filter_map(|m| match m {
                HostMessage::Event(EventEnvelope {
                    topic: Topic::Index,
                    event: ServerEvent::IndexUpsertProject(p),
                    ..
                }) if p.id == project.id => Some(p.icon_path.clone()),
                _ => None,
            })
            .collect()
    };
    let set = |png: Option<Vec<u8>>| Command::SetProjectIcon {
        project_id: project.id.clone(),
        png,
    };

    let (result, sent) = acked(&state, cx, 1, set(None));
    assert_eq!(
        (result, upserts(&sent), stored()),
        (Ok(CommandResponse::Unit), vec![None], None)
    );

    let mut previous = None::<PathBuf>;
    for id in [2, 3] {
        let (result, sent) = acked(&state, cx, id, set(Some(png.clone())));
        assert_eq!(result, Ok(CommandResponse::Unit));
        let [Some(ref saved)] = upserts(&sent)[..] else {
            panic!("expected single icon upsert")
        };
        let saved = saved.clone();
        assert_eq!(saved.parent(), Some(icons.as_path()));
        assert_eq!(std::fs::read(&saved).unwrap(), png);
        assert_eq!(stored().as_ref(), Some(&saved));
        if let Some(prev) = previous.replace(saved.clone()) {
            assert!(prev != saved && !prev.exists(), "replaced copy is deleted");
        }
    }

    let (result, sent) = acked(&state, cx, 4, set(None));
    assert_eq!(
        (result, upserts(&sent), stored()),
        (Ok(CommandResponse::Unit), vec![None], None)
    );
    assert!(
        !previous.unwrap().exists(),
        "reset deletes the managed copy"
    );
    assert!(source.exists());

    for (id, cmd) in [
        (
            5,
            Command::SetProjectIcon {
                project_id: "missing".into(),
                png: Some(png),
            },
        ),
        (6, set(Some(b"broken".to_vec()))),
    ] {
        let (result, sent) = acked(&state, cx, id, cmd);
        assert!(result.is_err() && upserts(&sent).is_empty(), "{id}");
    }
    assert!(stored().is_none() && std::fs::read_dir(&icons).unwrap().count() == 0);
}

fn provider_in_real_directories() -> (
    ProviderLauncher,
    ScriptedProvider,
    smol::channel::Receiver<agent::SessionOptions>,
) {
    let scripted = scripted_provider(ProviderKind::Codex);
    let (launched_tx, launched) = smol::channel::unbounded();
    let inner = scripted.launcher.clone();
    let launcher = ProviderLauncher(Arc::new(move |kind, options: agent::SessionOptions| {
        if !options.cwd.is_dir() {
            let err = AgentError::Spawn(format!(
                "working directory `{}` no longer exists",
                options.cwd.display()
            ));
            return Box::pin(std::future::ready(Err(err))) as ProviderLaunchFuture;
        }
        launched_tx.try_send(options.clone()).unwrap();
        (inner.0)(kind, options)
    }));
    (launcher, scripted, launched)
}

fn thread_in_moved_project(
    store: &TestStore,
    cx: &mut TestAppContext,
    launcher: ProviderLauncher,
) -> (TestEntity, Project) {
    let project = Project::from_root(store.root().join("before"));
    store.upsert_project(&project).unwrap();
    let mut meta = SessionMeta::new(ProviderKind::Codex, project.root.clone(), None);
    meta.id = "thread".into();
    meta.project_id = Some(project.id.clone());
    meta.resume_cursor = Some(agent::ResumeCursor(
        serde_json::json!({"thread_id": "native"}),
    ));
    store.upsert_meta(&meta).unwrap();
    for (ts, event) in [
        (1, ev::turn_started("turn-1")),
        (2, ev::assistant("assistant-1", "the earlier answer")),
        (3, ev::turn_done("turn-1")),
    ] {
        store.append_event("thread", ts, &event).unwrap();
    }
    let state = cx.new_entity({
        let mut s = TestClientState::new((**store).clone());
        s.set_provider_launcher(launcher);
        s
    });
    state.update(cx, |s, cx| s.select_session("thread", cx));
    cx.run_until(|s| {
        s.resident("thread")
            .is_some_and(|t| !t.timeline.entries.is_empty())
    });
    (state, project)
}

fn send(text: &str) -> Command {
    Command::SendTurn {
        session_id: "thread".into(),
        text: text.into(),
        attachment_paths: Vec::new(),
    }
}

#[test]
fn a_changed_root_delivers_what_a_missing_directory_left_queued() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-root-queued");
    let (launcher, scripted, launched) = provider_in_real_directories();
    let (state, project) = thread_in_moved_project(&store, cx, launcher);
    let moved_to = store.root().join("after");
    std::fs::create_dir_all(&moved_to).unwrap();

    let (result, mut sent) = acked(&state, cx, 1, send("do not lose me"));
    assert_eq!(result, Ok(CommandResponse::Unit));
    cx.run_until(|s| {
        s.resident("thread")
            .is_some_and(|t| matches!(t.runtime, Runtime::Idle))
    });
    cx.run_until_parked();
    sent.extend(cx.drain_outgoing());
    assert!(sent.iter().any(|m| matches!(
        m,
        HostMessage::Event(EventEnvelope {
            event: ServerEvent::Runtime(RuntimeNotification::Error(
                RuntimeError::WorkingDirectoryMissing { .. }
            )),
            ..
        })
    )));
    state.read(|s| {
        assert_eq!(
            s.resident("thread").unwrap().queue[0].text,
            "do not lose me"
        );
        assert!(
            !s.session_status_snapshot("thread")
                .unwrap()
                .activity
                .working
        );
    });

    let change = |root: PathBuf| Command::SetProjectRoot {
        project_id: project.id.clone(),
        root,
        move_files: false,
    };
    assert_eq!(
        state.cmd_err_code(cx, change(store.root().join("nowhere"))),
        "invalid_project_root"
    );
    state.read(|s| assert_eq!(s.resident("thread").unwrap().queue.len(), 1));

    state.cmd_ok(cx, change(moved_to.clone()));
    let SessionCommand::SendTurn { text, .. } = cx.run_until_command(&scripted.commands) else {
        panic!("expected queued message on new provider");
    };
    let options = launched.try_recv().unwrap();
    assert_eq!(options.cwd, moved_to);
    assert_eq!(
        options.resume,
        Some(agent::ResumeCursor(
            serde_json::json!({"thread_id": "native"})
        ))
    );
    assert_eq!(text, "do not lose me");
    assert!(launched.is_empty());
}

#[test]
fn a_changed_root_waits_for_a_live_provider() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-root-live");
    let (launcher, scripted, launched) = provider_in_real_directories();
    let (state, project) = thread_in_moved_project(&store, cx, launcher);
    let (original, moved_to) = (store.root().join("before"), store.root().join("after"));
    std::fs::create_dir_all(&original).unwrap();
    std::fs::create_dir_all(&moved_to).unwrap();

    state.cmd_ok(cx, send("first"));
    assert!(matches!(
        cx.run_until_recv(&scripted.commands),
        SessionCommand::SendTurn { .. }
    ));
    assert_eq!(launched.try_recv().unwrap().cwd, original);

    let set_root = Command::SetProjectRoot {
        project_id: project.id.clone(),
        root: moved_to,
        move_files: false,
    };
    assert_eq!(state.cmd_err_code(cx, set_root), "project_busy");
    assert!(scripted.commands.is_empty());
    state.read(|s| {
        assert_eq!(s.find_meta("thread").unwrap().cwd, original);
        assert!(matches!(
            s.resident("thread").unwrap().runtime,
            Runtime::Live(_)
        ));
    });
}

#[test]
fn an_import_that_fails_names_the_thread_and_why() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-import-failed");
    let project = Project::from_root(store.root().join("project"));
    std::fs::create_dir_all(&project.root).unwrap();
    store.upsert_project(&project).unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let sub = Subscription::new(Topic::ExternalImport {
        project_id: project.id.clone(),
    });
    state.deliver(cx, 100, ClientPayload::Subscribe(sub));
    let missing = store.root().join("history/gone.jsonl");
    let thread = tcode_protocol::ExternalThread {
        source: tcode_protocol::SourceTool::ClaudeCode,
        file: missing.clone(),
        external_id: "gone".into(),
        title_hint: None,
        last_active_ms: 1,
        profile_id: None,
    };
    state.dispatch_command(
        cx,
        1,
        Command::StartExternalImport {
            project_id: project.id,
            threads: vec![thread],
        },
    );
    let ((imported, skipped, failed), _) = cx.run_until_sent(|m| match m {
        HostMessage::Event(EventEnvelope {
            event:
                ServerEvent::ExternalImportStatusReplaced {
                    status: Some(s), ..
                },
            ..
        }) => match &s.state {
            tcode_protocol::ExternalImportState::Finished {
                imported,
                skipped,
                failed,
            } => Some((*imported, *skipped, failed.clone())),
            _ => None,
        },
        _ => None,
    });
    assert_eq!((imported, skipped, failed.len()), (0, 0, 1));
    assert!(failed[0].file == missing && !failed[0].error.is_empty());
}

#[test]
fn a_host_without_its_mcp_servers_says_so_when_the_first_thread_starts() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-mcp-unavailable");
    let projects = ["one", "two"].map(|name| {
        let project = Project::from_root(store.root().join(name));
        std::fs::create_dir_all(&project.root).unwrap();
        store.upsert_project(&project).unwrap();
        project
    });
    let scripted = scripted_provider(ProviderKind::ClaudeCode);
    let state = cx.new_entity({
        let mut s = TestClientState::new((*store).clone());
        s.set_provider_launcher(scripted.launcher);
        s
    });
    state.update(cx, |s, _| s.mcp_unavailable(Some("address in use".into())));
    for (id, p) in (1..).zip(&projects) {
        state.dispatch_command(
            cx,
            id,
            Command::StartDraft {
                project_id: p.id.clone(),
                cwd: p.root.clone(),
            },
        );
    }
    let drafts: Vec<String> = state.read(|s| s.residents.live.keys().cloned().collect());
    assert_eq!(drafts.len(), 2);
    for id in &drafts {
        state.update(cx, |s, cx| s.ensure_session_started(id, cx));
    }
    cx.run_until_parked();
    let told: Vec<_> = cx
        .drain_outgoing()
        .into_iter()
        .filter_map(|m| match m {
            HostMessage::Event(EventEnvelope {
                event:
                    ServerEvent::Runtime(RuntimeNotification::Error(RuntimeError::McpUnavailable {
                        error,
                    })),
                ..
            }) => Some(error),
            _ => None,
        })
        .collect();
    assert_eq!(told, ["address in use"]);
}

#[test]
fn each_profile_history_is_looked_for_where_its_cli_keeps_it() {
    use tcode_core::settings::{EnvVar, ProviderProfile, ProviderSettings, Settings};
    let config_dir = |v: &str| EnvVar {
        name: "CLAUDE_CONFIG_DIR".into(),
        value: v.into(),
        sensitive: false,
    };
    let mut settings = Settings::default();
    settings.provider_mut(ProviderKind::ClaudeCode).shared_env = vec![config_dir("/configured")];
    for (id, profile) in [
        (
            "work",
            ProviderSettings {
                home_path: Some("/profile-homes/work".into()),
                ..Default::default()
            },
        ),
        (
            "kimi",
            ProviderSettings {
                env: vec![config_dir("/elsewhere")],
                ..Default::default()
            },
        ),
    ] {
        settings.profiles.insert(
            id.into(),
            ProviderProfile {
                kind: ProviderKind::ClaudeCode,
                settings: profile,
            },
        );
    }
    let mut dirs = super::history_dirs(&settings, ProviderKind::ClaudeCode);
    dirs.sort();
    assert_eq!(
        dirs,
        [
            (None, PathBuf::from("/configured")),
            (Some("kimi".into()), PathBuf::from("/elsewhere")),
            (Some("work".into()), PathBuf::from("/profile-homes/work")),
        ]
    );
}

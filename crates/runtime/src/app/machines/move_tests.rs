use std::path::{Path, PathBuf};

use agent::test_support::ev;
use agent::{AgentEvent, ProviderKind};
use tcode_core::project::{Project, SessionMeta, WorktreeInfo};
use tcode_protocol::{
    Command, CommandResponse, EndedProjectMove, GroupAction, MachineRequest, MachineResponse,
    MoveBlocker, MoveOutcome, MovePart, MovePause, ProjectMoveStatus, ProjectMovesState,
    ProtocolError, Query, QueryResponse, ServerEvent, SessionStatus, Subscription, Topic,
};
use tcode_services::store::{Mutation, SessionStore};

use super::real_group::{Machine, TestDir};
use super::tests::{begin_turn, play};
use crate::app::scripted_provider;
use crate::app::test_support::McpClient;
use crate::pipe::HostServices;
use serde_json::json;

impl Machine {
    fn moves_until(&self, wanted: impl Fn(&[ProjectMoveStatus]) -> bool) -> Vec<ProjectMoveStatus> {
        loop {
            let env = self
                .events
                .recv_blocking()
                .expect("the host stopped before the move did");
            if let ServerEvent::ProjectMovesReplaced(state) = env.event
                && wanted(&state.moving)
            {
                return state.moving;
            }
        }
    }

    fn status_until(&self, wanted: impl Fn(&SessionStatus) -> bool) -> SessionStatus {
        loop {
            let env = self.events.recv_blocking().expect("the host stopped");
            if let ServerEvent::SessionStatusReplaced(status) = env.event
                && wanted(&status)
            {
                return *status;
            }
        }
    }

    fn moves_told_to_a_late_client(&self) -> ProjectMovesState {
        let conn = self.mux.attach(
            tcode_protocol::Principal::Full,
            tcode_client::attachment::AttachmentPolicy::LOCAL,
        );
        let client = tcode_client::HostLink::new(conn.to_host, conn.from_host);
        let pump = client.clone();
        smol::spawn(async move { pump.pump().await }).detach();
        let events = client.events();
        client
            .subscribe(Subscription::new(Topic::ProjectMoves))
            .unwrap();
        let state = loop {
            if let ServerEvent::ProjectMovesReplaced(s) =
                events.recv_blocking().expect("host stopped").event
            {
                break s;
            }
        };
        client.close();
        state
    }

    fn listed(&self) -> (Vec<Project>, Vec<SessionMeta>) {
        self.subscribe(Topic::Index);
        let index = loop {
            if let ServerEvent::IndexSnapshot(index) = self.events.recv_blocking().unwrap().event {
                break index;
            }
        };
        self.client
            .unsubscribe(Subscription::new(Topic::Index))
            .unwrap();
        let Ok(QueryResponse::ArchivedSessions(archived)) = self.query(Query::ArchivedSessions)
        else {
            panic!("no archived threads");
        };
        let Ok(QueryResponse::SettledSessions(settled)) = self.query(Query::SettledSessions {
            scope: Default::default(),
            before: None,
            limit: u32::MAX,
        }) else {
            panic!("no settled threads");
        };
        let mut sessions = index.sessions;
        for meta in settled.sessions {
            let Ok(QueryResponse::ThreadFamily(family)) = self.query(Query::ThreadFamily {
                session_id: meta.id,
            }) else {
                panic!("no family of a settled thread");
            };
            sessions.extend(family.sessions);
        }
        sessions.extend(archived.sessions);
        (index.projects, sessions)
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = tcode_services::process::command("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_AUTHOR_NAME", "tcode")
        .env("GIT_AUTHOR_EMAIL", "tcode@localhost")
        .env("GIT_COMMITTER_NAME", "tcode")
        .env("GIT_COMMITTER_EMAIL", "tcode@localhost")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

struct Seeded {
    project: Project,
    threads: Vec<SessionMeta>,
    worktree: PathBuf,
}

fn setup_pair() -> (TestDir, TestDir, Seeded, Machine, Machine) {
    let (desk_dir, laptop_dir) = (TestDir::new("desk"), TestDir::new("laptop"));
    let seeded = seed(&desk_dir.0);
    let (desk, laptop) = (
        Machine::start(&desk_dir.0, "Desk"),
        Machine::start(&laptop_dir.0, "Laptop"),
    );
    pair_for_moves(&desk, &laptop);
    (desk_dir, laptop_dir, seeded, desk, laptop)
}

fn seed(dir: &Path) -> Seeded {
    let root = dir.join("code").join("app");
    std::fs::create_dir_all(&root).unwrap();
    git(
        &root,
        &["-c", "init.templateDir=", "init", "--quiet", "-b", "main"],
    );
    git(&root, &["config", "commit.gpgSign", "false"]);
    std::fs::write(root.join("readme.md"), "app\n").unwrap();
    std::fs::write(root.join("bulk.bin"), [0xff; 1024]).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "--quiet", "-m", "initial"]);
    std::fs::write(root.join("readme.md"), "app, changed\n").unwrap();
    let data = dir.join("store");
    let wt = tcode_services::worktree::provision(&root, "feature", None, &data).unwrap();
    let project = Project {
        id: "desk-project".into(),
        name: "app".into(),
        root: root.clone(),
        quick_chat: false,
        icon_path: None,
        permission_defaults: Default::default(),
        former_ids: Vec::new(),
        created_at: 1,
    };
    let mut on_root = SessionMeta::new(ProviderKind::Codex, root.clone(), None);
    on_root.title = "On the root".into();
    let mut in_wt = SessionMeta::new(ProviderKind::Codex, wt.path.clone(), None);
    in_wt.title = "In a worktree".into();
    in_wt.worktree = Some(WorktreeInfo {
        root_project_path: root,
        base: wt.base,
        branch: wt.branch,
    });
    let mut archived = SessionMeta::new(ProviderKind::ClaudeCode, project.root.clone(), None);
    archived.title = "Archived".into();
    archived.archived_at = Some(2);
    let mut threads = vec![on_root, in_wt, archived];
    let attachments = tcode_services::user_files::attachment_dir(&data, &threads[0].id);
    std::fs::create_dir_all(&attachments).unwrap();
    std::fs::write(attachments.join("note.txt"), "an attachment\n").unwrap();
    let store = SessionStore::open_at(data).unwrap();
    let mut seed = vec![Mutation::upsert_project(project.clone())];
    for meta in &mut threads {
        meta.project_id = Some(project.id.clone());
        seed.push(Mutation::upsert_meta(meta.clone()));
        for event in [ev::turn_started("turn-1"), ev::turn_done("turn-1")] {
            seed.push(Mutation::append_event(&meta.id, 1, &event).unwrap());
        }
    }
    store.apply(&seed).unwrap();
    store.close().unwrap();
    Seeded {
        project,
        threads,
        worktree: wt.path,
    }
}

fn pair_for_moves(desk: &Machine, laptop: &Machine) {
    super::real_group::pair_group(desk, laptop);
    laptop.group(GroupAction::SetAcceptProjects(true));
    desk.subscribe(Topic::ProjectMoves);
    desk.moves_until(|m| m.is_empty());
}

fn move_to(
    desk: &Machine,
    laptop: &Machine,
    root: &Path,
) -> Result<CommandResponse, ProtocolError> {
    desk.command(Command::MoveProject {
        project_id: "desk-project".into(),
        machine: laptop.id(),
        root: root.display().to_string(),
        include_ignored: false,
    })
}

fn code(result: Result<CommandResponse, ProtocolError>) -> String {
    result.expect_err("the command was accepted").code
}

fn rename(id: &str) -> Command {
    Command::RenameSession {
        session_id: id.into(),
        title: "Renamed".into(),
    }
}

#[test]
fn a_project_moves_with_its_threads_and_the_desk_says_where_they_went() {
    let (desk_dir, laptop_dir, seeded, desk, laptop) = setup_pair();
    let history: Vec<_> = seeded
        .threads
        .iter()
        .map(|m| desk.store.read_events(&m.id).unwrap())
        .collect();
    let root = laptop_dir.0.join("code").join("app");

    move_to(&desk, &laptop, &root).unwrap();
    let begun = desk.moves_until(|m| !m.is_empty());
    desk.moves_until(|m| m.is_empty());
    assert!(
        !desk_dir
            .0
            .join("store/moves/out")
            .join(&begun[0].move_id)
            .exists()
    );
    assert_eq!(
        git(&seeded.project.root, &["for-each-ref", "refs/tcode/move"]),
        ""
    );

    let (projects, threads) = laptop.listed();
    let [project] = projects.as_slice() else {
        panic!("the laptop lists {projects:?}")
    };
    assert_eq!((project.name.as_str(), &project.root), ("app", &root));
    for (meta, before) in seeded.threads.iter().zip(&history) {
        let arrived = threads
            .iter()
            .find(|a| a.id == meta.id)
            .unwrap_or_else(|| panic!("{} missing", meta.title));
        assert_eq!(
            (arrived.project_id.as_deref(), arrived.archived_at),
            (Some(project.id.as_str()), meta.archived_at)
        );
        let events = laptop.store.read_events(&meta.id).unwrap();
        let (moved, kept) = events.split_last().unwrap();
        assert_eq!(
            kept.iter().map(|r| &r.event).collect::<Vec<_>>(),
            before.iter().map(|r| &r.event).collect::<Vec<_>>()
        );
        assert_eq!(
            moved.event,
            AgentEvent::ThreadMoved {
                from_machine_name: "Desk".into()
            }
        );
    }
    let in_wt = threads
        .iter()
        .find(|m| m.id == seeded.threads[1].id)
        .unwrap();
    assert!(in_wt.cwd.starts_with(laptop_dir.0.join("store/worktrees")));
    let note = tcode_services::user_files::attachment_dir(
        &laptop_dir.0.join("store"),
        &seeded.threads[0].id,
    )
    .join("note.txt");
    assert_eq!(std::fs::read_to_string(note).unwrap(), "an attachment\n");

    let (projects, threads) = desk.listed();
    assert!(
        projects.is_empty() && threads.is_empty() && seeded.project.root.join("bulk.bin").exists()
    );
    let told = desk.moves_told_to_a_late_client();
    assert_eq!(told.moving, []);
    let mut thread_ids: Vec<_> = seeded.threads.iter().map(|m| m.id.clone()).collect();
    thread_ids.sort();
    let [mut ended] = told.ended.try_into().expect("one move ended");
    ended.thread_ids.sort();
    assert_eq!(
        ended,
        EndedProjectMove {
            move_id: begun[0].move_id.clone(),
            project_id: seeded.project.id.clone(),
            project_name: "app".into(),
            machine: laptop.id(),
            thread_ids,
            outcome: MoveOutcome::Moved,
        }
    );
    let first = seeded.threads[0].id.clone();
    assert_eq!(
        desk.query(Query::MovedThread {
            thread_id: first.clone()
        }),
        Ok(QueryResponse::MovedThread(Some(laptop.id())))
    );
    assert_eq!(
        code(desk.command(rename(&first))),
        super::moves::THREAD_MOVED
    );
}

fn laptop_refuses_the_commit(laptop_dir: &TestDir, seeded: &Seeded) -> PathBuf {
    let taken = tcode_services::user_files::attachment_dir(
        &laptop_dir.0.join("store"),
        &seeded.threads[0].id,
    );
    std::fs::create_dir_all(&taken).unwrap();
    taken
}

fn refused(desk: &Machine) -> ProjectMoveStatus {
    desk.moves_until(|m| {
        m.iter()
            .any(|s| matches!(s.paused, Some(MovePause::Failed { .. })))
    })
    .remove(0)
}

#[test]
fn a_cancelled_move_leaves_both_machines_as_they_were() {
    let (desk_dir, laptop_dir, seeded, desk, laptop) = setup_pair();
    laptop_refuses_the_commit(&laptop_dir, &seeded);
    let root = &seeded.project.root;
    let (status, refs, listed) = (
        git(root, &["status", "--porcelain=v2", "--branch"]),
        git(root, &["for-each-ref"]),
        desk.listed(),
    );

    move_to(&desk, &laptop, &laptop_dir.0.join("app")).unwrap();
    let waiting = refused(&desk);
    let staged = laptop_dir.0.join("store/moves/in").join(&waiting.move_id);
    assert!(staged.exists());
    let first = seeded.threads[0].id.clone();
    assert_eq!(
        code(desk.command(rename(&first))),
        super::moves::PROJECT_MOVING
    );
    desk.command(Command::CancelProjectMove {
        project_id: seeded.project.id.clone(),
        force: false,
    })
    .unwrap();

    assert_eq!(desk.listed(), listed);
    assert_eq!(git(root, &["status", "--porcelain=v2", "--branch"]), status);
    assert_eq!(git(root, &["for-each-ref"]), refs);
    assert!(seeded.worktree.join(".git").exists());
    assert!(
        !desk_dir
            .0
            .join("store/moves/out")
            .join(&waiting.move_id)
            .exists()
    );
    assert!(!staged.exists() && laptop.listed().0.is_empty());
    desk.command(rename(&first)).unwrap();
    let told = desk.moves_told_to_a_late_client();
    assert_eq!(told.moving, []);
    let [ended] = told.ended.try_into().expect("one move ended");
    assert_eq!(
        (ended.move_id, ended.project_id, ended.outcome),
        (
            waiting.move_id,
            seeded.project.id,
            MoveOutcome::Cancelled { forced: false }
        )
    );
}

#[test]
fn a_repeated_commit_makes_nothing_twice_and_a_known_thread_is_refused() {
    let (_desk_dir, laptop_dir, seeded, desk, laptop) = setup_pair();
    move_to(&desk, &laptop, &laptop_dir.0.join("app")).unwrap();
    let begun = desk.moves_until(|m| !m.is_empty());
    desk.moves_until(|m| m.is_empty());
    let (projects, threads) = laptop.listed();

    let again = smol::block_on(desk.link.call(
        &laptop.id(),
        MachineRequest::MoveCommit {
            move_id: begun[0].move_id.clone(),
        },
        None,
    ));
    assert_eq!(
        again,
        Ok(MachineResponse::MoveCommitted {
            project_id: projects[0].id.clone()
        })
    );
    assert_eq!(laptop.listed(), (projects, threads));

    let req = MachineRequest::MoveBegin {
        move_id: "another".into(),
        project_name: "app".into(),
        root: laptop_dir.0.join("elsewhere").display().to_string(),
        git: true,
        thread_ids: vec![seeded.threads[0].id.clone()],
        parts: vec![MovePart {
            name: "manifest.json".into(),
            size: 1,
            sha256: String::new(),
        }],
        project_id: None,
        former_ids: Vec::new(),
    };
    let known = smol::block_on(desk.link.call(&laptop.id(), req, None));
    assert_eq!(known.map_err(|e| e.code), Err("thread_exists".into()));
    assert!(!laptop_dir.0.join("store/moves/in/another").exists());
}

#[test]
fn a_thread_whose_worktree_is_gone_blocks_the_move_before_anything_is_sent() {
    let (_desk_dir, laptop_dir, seeded, desk, laptop) = setup_pair();
    std::fs::remove_dir_all(&seeded.worktree).unwrap();

    let refused = move_to(&desk, &laptop, &laptop_dir.0.join("app")).expect_err("the move began");
    assert_eq!(refused.code, "move_blocked");
    let expected = [MoveBlocker::MissingCheckout {
        thread: "In a worktree".into(),
        path: seeded.worktree.display().to_string(),
    }];
    assert_eq!(refused.message, serde_json::to_string(&expected).unwrap());
    assert!(!laptop_dir.0.join("store/moves").exists());
    desk.command(rename(&seeded.threads[0].id)).unwrap();
}

#[test]
fn a_project_move_drops_the_exited_tabs_of_moved_threads() {
    let (desk_dir, laptop_dir) = (TestDir::new("desk"), TestDir::new("laptop"));
    let seeded = seed(&desk_dir.0);
    let harness = scripted_provider(ProviderKind::Codex);
    let mut services = HostServices {
        provider_launcher: harness.launcher.clone(),
        ..Default::default()
    };
    services.start_mcp_servers(false);
    let desk = Machine::start_with(&desk_dir.0, "Desk", services);
    let laptop = Machine::start(&laptop_dir.0, "Laptop");
    pair_for_moves(&desk, &laptop);
    laptop_refuses_the_commit(&laptop_dir, &seeded);

    let session_id = seeded.threads[0].id.clone();
    let status = Topic::SessionStatus {
        session_id: session_id.clone(),
    };
    desk.subscribe(status.clone());
    desk.command(Command::SendTurn {
        session_id,
        text: "Open a terminal".into(),
        attachment_paths: Vec::new(),
    })
    .unwrap();
    let options = harness.launches.recv_blocking().unwrap();
    begin_turn(&harness, "turn-2");
    let tools = McpClient::connect_server(&options, agent::McpRegistration::SERVER_NAME_TERMINAL);
    let opened = tools.call("terminal_open", json!({})).unwrap();
    let end_it = json!({"terminal": opened["terminal"], "text": "exit\r"});
    tools.call("terminal_type", end_it).unwrap();
    desk.status_until(|status| status.terminals.iter().any(|tab| tab.exited));
    play(&harness, [ev::turn_done("turn-2")]);
    desk.status_until(|status| status.running_turn.is_none());
    desk.client
        .unsubscribe(Subscription::new(status.clone()))
        .unwrap();

    move_to(&desk, &laptop, &laptop_dir.0.join("app")).unwrap();
    refused(&desk);
    desk.command(Command::CancelProjectMove {
        project_id: seeded.project.id,
        force: false,
    })
    .unwrap();
    desk.subscribe(status);
    assert_eq!(desk.status_until(|_| true).terminals, []);
}

#[test]
fn an_agent_in_a_moved_thread_reaches_its_project_by_the_old_id_and_is_told_where_older_threads_stayed()
 {
    let (desk_dir, laptop_dir) = (TestDir::new("desk"), TestDir::new("laptop"));
    let seeded = seed(&desk_dir.0);
    let stayed = SessionMeta::new(ProviderKind::Codex, desk_dir.0.clone(), None);
    let store = SessionStore::open_at(desk_dir.0.join("store")).unwrap();
    store.upsert_meta(&stayed).unwrap();
    store.close().unwrap();
    let harness = scripted_provider(ProviderKind::Codex);
    let mut services = HostServices {
        provider_launcher: harness.launcher.clone(),
        ..Default::default()
    };
    services.start_mcp_servers(false);
    let desk = Machine::start(&desk_dir.0, "Desk");
    let laptop = Machine::start_with(&laptop_dir.0, "Laptop", services);
    pair_for_moves(&desk, &laptop);
    move_to(&desk, &laptop, &laptop_dir.0.join("code").join("app")).unwrap();
    desk.moves_until(|m| !m.is_empty());
    desk.moves_until(|m| m.is_empty());
    let (projects, _) = laptop.listed();
    let [project] = projects.as_slice() else {
        panic!("the laptop lists {projects:?}")
    };

    laptop
        .command(Command::SendTurn {
            session_id: seeded.threads[0].id.clone(),
            text: "Look back".into(),
            attachment_paths: Vec::new(),
        })
        .unwrap();
    let options = harness.launches.recv_blocking().unwrap();
    begin_turn(&harness, "turn-2");
    let tools = McpClient::connect_server(&options, agent::McpRegistration::SERVER_NAME_CONTROL);

    let git = tools
        .call(
            "get_git",
            json!({"project_id": "desk-project", "what": "status"}),
        )
        .unwrap();
    assert_eq!(git["project_id"], json!(project.id));
    let refused = tools
        .call("get_thread", json!({"thread_id": stayed.id}))
        .unwrap_err();
    assert!(
        refused.contains(&format!("unknown thread: {}", stayed.id)) && refused.contains(&desk.id()),
        "{refused}"
    );
}

#[test]
fn a_moving_project_takes_no_new_thread_and_its_threads_acknowledge_nothing_until_the_move_ends() {
    let (desk_dir, laptop_dir) = (TestDir::new("desk"), TestDir::new("laptop"));
    let seeded = seed(&desk_dir.0);
    let other_root = desk_dir.0.join("code").join("other");
    std::fs::create_dir_all(&other_root).unwrap();
    let mut other = Project::from_root(other_root.clone());
    other.id = "desk-other".into();
    let mut outside = SessionMeta::new(ProviderKind::Codex, other_root, None);
    outside.project_id = Some(other.id.clone());
    let store = SessionStore::open_at(desk_dir.0.join("store")).unwrap();
    store
        .apply(&[
            Mutation::upsert_project(other),
            Mutation::upsert_meta(outside.clone()),
        ])
        .unwrap();
    store.close().unwrap();
    let harness = scripted_provider(ProviderKind::Codex);
    let mut services = HostServices {
        provider_launcher: harness.launcher.clone(),
        ..Default::default()
    };
    services.start_mcp_servers(false);
    let desk = Machine::start_with(&desk_dir.0, "Desk", services);
    let laptop = Machine::start(&laptop_dir.0, "Laptop");
    pair_for_moves(&desk, &laptop);
    laptop_refuses_the_commit(&laptop_dir, &seeded);
    desk.command(Command::SendTurn {
        session_id: outside.id.clone(),
        text: "Work beside the move".into(),
        attachment_paths: Vec::new(),
    })
    .unwrap();
    let options = harness.launches.recv_blocking().unwrap();
    begin_turn(&harness, "turn-1");
    let tools = McpClient::connect_server(&options, agent::McpRegistration::SERVER_NAME_CONTROL);

    move_to(&desk, &laptop, &laptop_dir.0.join("app")).unwrap();
    refused(&desk);
    let started = tools
        .call(
            "start_thread",
            json!({"project_id": "desk-project", "provider": "codex", "message": "Join in",
                   "request_id": "join"}),
        )
        .unwrap_err();
    assert!(started.contains("moving to another machine"), "{started}");
    let moved_in = tools
        .call(
            "move_thread",
            json!({"thread_id": "self", "project_id": "desk-project"}),
        )
        .unwrap_err();
    assert!(moved_in.contains("moving to another machine"), "{moved_in}");
    let notice = |from: &Machine| {
        smol::block_on(from.link.call(
            &desk.id(),
            MachineRequest::Moved {
                thread_id: seeded.threads[0].id.clone(),
                machine: from.id(),
            },
            None,
        ))
    };
    assert_eq!(
        notice(&laptop).map_err(|error| error.code),
        Err(tcode_client::machines::RETRY_LATER.to_owned())
    );

    desk.command(Command::CancelProjectMove {
        project_id: seeded.project.id.clone(),
        force: false,
    })
    .unwrap();
    assert_eq!(notice(&laptop), Ok(MachineResponse::Done));
}

fn join(member: &Machine, newcomer: &Machine) {
    let link = member.endpoint.as_ref().unwrap().new_invitation().url();
    newcomer.group(GroupAction::Join {
        link,
        address: Some("127.0.0.1".into()),
        access: None,
    });
}

#[test]
fn only_the_machine_that_began_a_move_can_write_commit_or_end_it() {
    let (_desk_dir, laptop_dir, seeded, desk, laptop) = setup_pair();
    let phone_dir = TestDir::new("phone");
    let phone = Machine::start(&phone_dir.0, "Phone");
    join(&laptop, &phone);
    laptop_refuses_the_commit(&laptop_dir, &seeded);
    move_to(&desk, &laptop, &laptop_dir.0.join("app")).unwrap();
    let move_id = refused(&desk).move_id;
    let staged = laptop_dir.0.join("store/moves/in").join(&move_id);
    let begin = std::fs::read(staged.join("begin.json")).unwrap();
    let from_phone = |request| smol::block_on(phone.link.call(&laptop.id(), request, None));
    let part = MovePart {
        name: "manifest.json".into(),
        size: 2,
        sha256: String::new(),
    };

    let replaced = from_phone(MachineRequest::MoveBegin {
        move_id: move_id.clone(),
        project_name: "app".into(),
        root: phone_dir.0.join("app").display().to_string(),
        git: false,
        thread_ids: Vec::new(),
        parts: vec![part],
        project_id: Some("phone-project".into()),
        former_ids: Vec::new(),
    });
    assert!(replaced.is_err(), "{replaced:?}");
    assert!(
        from_phone(MachineRequest::MoveChunk {
            move_id: move_id.clone(),
            part: "manifest.json".into(),
            offset: 0,
            bytes: b"{}".to_vec(),
        })
        .is_err()
    );
    std::fs::remove_dir_all(laptop_refuses_the_commit(&laptop_dir, &seeded)).unwrap();
    assert_eq!(
        from_phone(MachineRequest::MoveCommit {
            move_id: move_id.clone()
        })
        .map_err(|error| error.code),
        Err("move_not_staged".to_owned())
    );
    assert_eq!(
        from_phone(MachineRequest::MoveStatus {
            move_id: move_id.clone()
        }),
        Ok(MachineResponse::MoveState(
            tcode_protocol::MoveState::Unknown
        ))
    );
    from_phone(MachineRequest::MoveAbort {
        move_id: move_id.clone(),
    })
    .unwrap();
    assert_eq!(std::fs::read(staged.join("begin.json")).unwrap(), begin);
    assert!(laptop.listed().0.is_empty());

    desk.command(Command::ResumeProjectMove {
        project_id: seeded.project.id.clone(),
    })
    .unwrap();
    desk.moves_until(|m| m.is_empty());
    assert_eq!(laptop.listed().0.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_cancelled_move_keeps_asking_until_the_other_machine_has_let_its_copy_go() {
    use std::os::unix::fs::PermissionsExt as _;
    let (_desk_dir, laptop_dir, seeded, desk, laptop) = setup_pair();
    laptop_refuses_the_commit(&laptop_dir, &seeded);
    move_to(&desk, &laptop, &laptop_dir.0.join("app")).unwrap();
    let move_id = refused(&desk).move_id;
    let incoming = laptop_dir.0.join("store/moves/in");
    let staged = incoming.join(&move_id);
    let held = |mode| std::fs::set_permissions(&incoming, std::fs::Permissions::from_mode(mode));
    held(0o555).unwrap();

    desk.command(Command::CancelProjectMove {
        project_id: seeded.project.id.clone(),
        force: false,
    })
    .unwrap();
    let records = desk.store.project_moves().unwrap();
    held(0o755).unwrap();
    assert_eq!(records.len(), 1);
    while staged.exists() {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[test]
fn a_project_moved_twice_is_still_found_by_the_id_it_had_first() {
    let (_desk_dir, laptop_dir, _seeded, desk, laptop) = setup_pair();
    let phone_dir = TestDir::new("phone");
    let phone = Machine::start(&phone_dir.0, "Phone");
    join(&laptop, &phone);
    phone.group(GroupAction::SetAcceptProjects(true));
    move_to(&desk, &laptop, &laptop_dir.0.join("code").join("app")).unwrap();
    desk.moves_until(|m| !m.is_empty());
    desk.moves_until(|m| m.is_empty());
    let (projects, _) = laptop.listed();
    let on_laptop = projects[0].id.clone();

    laptop.subscribe(Topic::ProjectMoves);
    laptop.moves_until(|m| m.is_empty());
    laptop
        .command(Command::MoveProject {
            project_id: on_laptop.clone(),
            machine: phone.id(),
            root: phone_dir.0.join("app").display().to_string(),
            include_ignored: false,
        })
        .unwrap();
    laptop.moves_until(|m| !m.is_empty());
    laptop.moves_until(|m| m.is_empty());

    let (projects, _) = phone.listed();
    let [project] = projects.as_slice() else {
        panic!("the phone lists {projects:?}")
    };
    for old in ["desk-project", on_laptop.as_str()] {
        assert_eq!(
            tcode_core::project::mentioned_project(&projects, old).map(|p| &p.id),
            Some(&project.id),
            "{old}"
        );
    }
}

#[test]
fn a_subagent_whose_project_moves_stays_its_leads_subagent_on_the_machine_it_moved_to() {
    let (desk_dir, laptop_dir) = (TestDir::new("desk"), TestDir::new("laptop"));
    let seeded = seed(&desk_dir.0);
    let other_root = desk_dir.0.join("code").join("other");
    std::fs::create_dir_all(&other_root).unwrap();
    let mut other = Project::from_root(other_root.clone());
    other.id = "desk-other".into();
    let mut lead = SessionMeta::new(ProviderKind::Codex, other_root, None);
    lead.title = "Lead".into();
    lead.project_id = Some(other.id.clone());
    let mut child = SessionMeta::new(ProviderKind::Codex, seeded.project.root.clone(), None);
    child.title = "Acknowledge subagent reply".into();
    child.project_id = Some(seeded.project.id.clone());
    child.parent_session_id = Some(lead.id.clone());
    child.started_by = Some(tcode_core::control::StartedBy {
        thread_id: lead.id.clone(),
        request_id: "child-1".into(),
        machine: None,
    });
    child.expectation = Some(tcode_core::project::ChildExpectation {
        state: tcode_core::settlement::AgentReport::Reported,
        undelivered: Some("Done: it builds.".into()),
        ..tcode_core::project::ChildExpectation::opened(1)
    });
    let store = SessionStore::open_at(desk_dir.0.join("store")).unwrap();
    let mut seed = vec![
        Mutation::upsert_project(other),
        Mutation::upsert_meta(lead.clone()),
        Mutation::upsert_meta(child.clone()),
    ];
    for event in [ev::turn_started("turn-1"), ev::turn_done("turn-1")] {
        seed.push(Mutation::append_event(&child.id, 1, &event).unwrap());
    }
    store.apply(&seed).unwrap();
    store.close().unwrap();
    let harness = scripted_provider(ProviderKind::Codex);
    let services = HostServices {
        provider_launcher: harness.launcher.clone(),
        ..Default::default()
    };
    let desk = Machine::start_with(&desk_dir.0, "Desk", services);
    let laptop = Machine::start(&laptop_dir.0, "Laptop");
    pair_for_moves(&desk, &laptop);
    harness.launches.recv_blocking().unwrap();
    let owed = |machine: &Machine| {
        machine
            .listed()
            .1
            .into_iter()
            .find(|meta| meta.id == child.id)
            .and_then(|meta| meta.expectation?.undelivered)
    };
    assert_eq!(owed(&desk).as_deref(), Some("Done: it builds."));

    move_to(&desk, &laptop, &laptop_dir.0.join("code").join("app")).unwrap();
    desk.moves_until(|m| !m.is_empty());
    desk.moves_until(|m| m.is_empty());

    let (_, threads) = desk.listed();
    let kept = threads.iter().find(|meta| meta.id == lead.id).unwrap();
    assert!(threads.iter().all(|meta| meta.id != child.id));
    let [remote] = kept.remote_children.as_slice() else {
        panic!("the lead knows {:?}", kept.remote_children)
    };
    assert_eq!(
        (
            remote.machine.as_str(),
            remote.thread_id.as_str(),
            remote.title.as_str(),
            remote.request_id.as_str(),
            remote.subagent,
            remote.state,
        ),
        (
            laptop.id().as_str(),
            child.id.as_str(),
            "Acknowledge subagent reply",
            "child-1",
            true,
            tcode_core::control::RemoteChildState::Reported,
        )
    );
    let (_, threads) = laptop.listed();
    let arrived = threads.iter().find(|meta| meta.id == child.id).unwrap();
    assert_eq!(
        (arrived.parent_session_id.as_ref(), &arrived.remote_parent),
        (
            None,
            &Some(tcode_core::control::RemoteParent {
                machine: desk.id(),
                thread_id: lead.id.clone(),
                title: "Lead".into(),
            })
        )
    );

    let told = begin_turn(&harness, "lead-1");
    assert!(told.contains("Done: it builds."), "{told}");
    while owed(&laptop).is_some() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

use super::tests::PipeHost;
use super::*;
use agent::test_support::TempDir;
use tcode_protocol::ProjectCloneState;
use tcode_protocol::test_support::{cmd, status_topic};
use tcode_services::user_files::UserDirectories;

fn clock() -> crate::clock::HostClock {
    crate::clock::HostClock::manual(&crate::clock::ManualClock::starting_at(
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_780_000_000),
    ))
}

fn fixture(documents: bool) -> PipeHost {
    PipeHost::with_services("project-creation", |root| {
        let store = SessionStore::open_at(root.join("data")).unwrap();
        let services = HostServices {
            user_directories: UserDirectories {
                home: Some(root.join("home")),
                documents: documents.then(|| root.join("documents")),
            },
            clock: clock(),
            ..HostServices::default()
        };
        (store, services)
    })
}

fn start_scratch(pipe: &PipeHost) -> String {
    let CommandResponse::SessionId(Some(id)) = pipe.cmd(Command::StartScratchDraft) else {
        panic!("expected session id");
    };
    id
}

#[test]
fn create_new_project_creates_and_registers_a_host_directory() {
    let pipe = fixture(true);
    let root = pipe.dir.path();
    pipe.sub(Topic::Index);
    let command = Command::CreateNewProject {
        name: "  my-project  ".into(),
        parent: None,
    };
    let CommandResponse::ProjectId(Some(id)) = pipe.cmd(command.clone()) else {
        panic!("expected project id");
    };
    let expected = root.join("home/TcodeProjects/my-project");
    assert!(expected.is_dir());
    let ServerEvent::IndexUpsertProject(project) =
        pipe.next(|e| matches!(e, ServerEvent::IndexUpsertProject(p) if p.id == id))
    else {
        unreachable!()
    };
    assert_eq!((&project.root, project.quick_chat), (&expected, false));
    assert_eq!(pipe.cmd(command), CommandResponse::ProjectId(Some(id)));
    for name in ["nested/project", r"nested\project", "", " ", ".", ".."] {
        let err = pipe
            .link
            .command_blocking(Command::CreateNewProject {
                name: name.into(),
                parent: None,
            })
            .unwrap_err();
        assert_eq!(err.code, "invalid_project_root", "name: {name:?}");
    }
    assert!(!root.join("home/TcodeProjects/nested").exists());

    pipe.cmd(Command::PatchSettings {
        patch: tcode_core::settings::SettingsPatch::NewProjectDir(Some("~/Work".into())),
    });
    for dir in ["Elsewhere", "~someone/Work"] {
        let err = pipe
            .link
            .command_blocking(Command::PatchSettings {
                patch: tcode_core::settings::SettingsPatch::NewProjectDir(Some(dir.into())),
            })
            .unwrap_err();
        assert_eq!(err.code, "invalid_settings", "dir: {dir:?}");
    }
    pipe.cmd(Command::CreateNewProject {
        name: "elsewhere".into(),
        parent: None,
    });
    assert!(root.join("home/Work/elsewhere").is_dir());
    pipe.cmd(Command::CreateNewProject {
        name: "chosen".into(),
        parent: Some("~/Given/".into()),
    });
    assert!(root.join("home/Given/chosen").is_dir());
    pipe.shutdown();
}

fn next_clones(
    pipe: &PipeHost,
    wanted: impl Fn(&[tcode_protocol::ProjectClone]) -> bool,
) -> Vec<tcode_protocol::ProjectClone> {
    let ServerEvent::ProjectClonesReplaced(clones) =
        pipe.next(|e| matches!(e, ServerEvent::ProjectClonesReplaced(clones) if wanted(clones)))
    else {
        unreachable!()
    };
    clones
}

fn clone_into_work(url: String) -> Command {
    Command::CloneProject {
        url,
        name: "app".into(),
        parent: Some("~/Work".into()),
    }
}

#[test]
fn a_clone_becomes_a_project_only_when_git_succeeds() {
    let pipe = fixture(true);
    let source = pipe.dir.path().join("source");
    let url = format!(
        "file:///{}",
        source
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    let root = pipe.dir.path().join("home/Work/app");
    pipe.sub(Topic::Index);
    pipe.sub(Topic::ProjectClones);
    let clone = || match pipe.cmd(clone_into_work(url.clone())) {
        CommandResponse::ProjectId(Some(id)) => id,
        other => panic!("expected project id, got {other:?}"),
    };
    let fail = |id: String| {
        let failed = next_clones(
            &pipe,
            |clones| matches!(clones, [clone] if matches!(clone.state, ProjectCloneState::Failed { .. })),
        );
        let ProjectCloneState::Failed { message } = &failed[0].state else {
            unreachable!()
        };
        assert!(message.contains("fatal: "), "git's own words: {message}");
        pipe.cmd(Command::CancelProjectClone { project_id: id });
        next_clones(&pipe, |clones| clones.is_empty());
    };

    fail(clone());
    assert!(!root.exists(), "a failed clone leaves no folder");

    std::fs::create_dir_all(&source).unwrap();
    tcode_services::git::run_git(&source, &["init"]).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("mine.txt"), "mine").unwrap();
    fail(clone());
    assert_eq!(std::fs::read(root.join("mine.txt")).unwrap(), b"mine");

    std::fs::remove_dir_all(&root).unwrap();
    let id = clone();
    let ServerEvent::IndexUpsertProject(project) =
        pipe.next(|e| matches!(e, ServerEvent::IndexUpsertProject(_)))
    else {
        unreachable!()
    };
    assert_eq!((&project.id, &project.root), (&id, &root));
    assert!(root.join(".git").is_dir());
    next_clones(&pipe, |clones| clones.is_empty());
    pipe.shutdown();
}

#[test]
fn stopping_a_clone_ends_git_and_removes_what_it_wrote() {
    let pipe = fixture(true);
    let silent = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = silent.local_addr().unwrap().port();
    pipe.sub(Topic::ProjectClones);
    let CommandResponse::ProjectId(Some(project_id)) =
        pipe.cmd(clone_into_work(format!("git://127.0.0.1:{port}/app")))
    else {
        panic!("expected project id");
    };
    let _connection = silent.accept().unwrap();
    next_clones(&pipe, |clones| clones.len() == 1);
    let root = pipe.dir.path().join("home/Work/app");
    assert!(root.is_dir());
    pipe.cmd(Command::CancelProjectClone { project_id });
    next_clones(&pipe, |clones| clones.is_empty());
    assert!(!root.exists());
    pipe.shutdown();
}

#[test]
fn create_project_reads_the_root_as_a_host_path() {
    let pipe = fixture(true);
    pipe.sub(Topic::Index);
    let folder = pipe.dir.path().join("home/src/app");
    std::fs::create_dir_all(&folder).unwrap();
    let create = |root: std::path::PathBuf| match pipe.cmd(cmd::create_project(root)) {
        CommandResponse::ProjectId(Some(id)) => id,
        other => panic!("expected project id, got {other:?}"),
    };

    let id = create("~/src/app/".into());
    let ServerEvent::IndexUpsertProject(project) =
        pipe.next(|e| matches!(e, ServerEvent::IndexUpsertProject(p) if p.id == id))
    else {
        unreachable!()
    };
    assert_eq!(project.root, folder);
    assert_eq!(create(pipe.dir.path().join("home/src/other/../app/")), id);
    assert_eq!(create(folder), id);
    assert_eq!(
        pipe.link
            .command_blocking(cmd::create_project("~someone/src"))
            .unwrap_err()
            .code,
        "invalid_project_root"
    );
    pipe.shutdown();
}

#[test]
fn scratch_draft_uses_todays_host_documents_directory_and_reuses_the_draft() {
    for documents in [true, false] {
        let pipe = fixture(documents);
        let root = pipe.dir.path();
        pipe.sub(Topic::Index);
        pipe.next(|e| matches!(e, ServerEvent::IndexSnapshot(_)));
        let id = start_scratch(&pipe);
        let project_root = root.join(if documents {
            "documents/Tcode"
        } else {
            "home/Documents/Tcode"
        });
        let ServerEvent::IndexUpsertProject(project) =
            pipe.next(|e| matches!(e, ServerEvent::IndexUpsertProject(_)))
        else {
            unreachable!()
        };
        assert_eq!(project.root, project_root);
        assert!(
            project.quick_chat,
            "new scratch drafts are replicated as quick chats"
        );
        pipe.sub(status_topic(&id));
        let topic = status_topic(&id);
        let session = super::tests::next_event(&pipe.events, |e| {
            e.topic == topic && matches!(&e.event, ServerEvent::SessionStatusReplaced(_))
        });
        let ServerEvent::SessionStatusReplaced(status) = session.event else {
            unreachable!()
        };
        assert_eq!(status.cwd, project_root.join(clock().today().to_string()));
        assert_eq!(
            pipe.cmd(Command::StartScratchDraft),
            CommandResponse::SessionId(Some(id))
        );
        assert!(status.cwd.is_dir() && status.draft);
        assert_eq!(status.project_id.as_deref(), Some(project.id.as_str()));
        pipe.shutdown();
    }
}

#[test]
fn attached_images_keep_their_names_and_two_of_one_name_stay_apart() {
    let pipe = fixture(true);
    let session_id = start_scratch(&pipe);
    let dir = pipe.dir.path().join("data/attachments").join(&session_id);
    let save = |bytes: &[u8]| {
        let Ok(QueryResponse::SavedAttachment(path)) = pipe.query(Query::SaveAttachment {
            dir: dir.clone(),
            bytes: bytes.to_vec(),
            ext: "png".into(),
            name: Some("../../shot.heic".into()),
        }) else {
            panic!("attachment refused");
        };
        path
    };
    let (first, second) = (save(b"first"), save(b"second"));
    for path in [&first, &second] {
        assert!(path.starts_with(&dir));
        assert_eq!(path.file_name().unwrap(), "shot.png");
    }
    assert_eq!(
        pipe.query(Query::RemoveUserFile { path: first }),
        Ok(QueryResponse::UserFileRemoved)
    );
    assert_eq!(std::fs::read(&second).unwrap(), b"second");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn uploads_land_in_the_scratch_directory_and_leave_with_their_thread() {
    let pipe = fixture(true);
    let root = pipe.dir.path().to_path_buf();
    let session_id = start_scratch(&pipe);
    let begin = |name: &str| {
        let Ok(QueryResponse::UploadBegun(path)) = pipe.query(Query::BeginUpload {
            session_id: session_id.clone(),
            name: name.into(),
            size: 6,
        }) else {
            panic!("upload refused");
        };
        path
    };
    let today = root
        .join("documents/Tcode")
        .join(clock().today().to_string());

    let path = begin("../../notes.txt");
    assert!(path.starts_with(today.join("uploads").join(&session_id)));
    assert_eq!(path.file_name().unwrap(), "notes.txt");
    let write = |path: &std::path::Path, offset, bytes: &[u8]| {
        pipe.query(Query::WriteUpload {
            session_id: session_id.clone(),
            path: path.to_owned(),
            offset,
            bytes: bytes.to_vec(),
        })
    };
    assert_eq!(write(&path, 0, b"abc"), Ok(QueryResponse::UploadWritten));
    assert_eq!(write(&path, 3, b"def"), Ok(QueryResponse::UploadWritten));
    assert!(
        write(&path, 3, b"def").is_err(),
        "a stale offset is refused"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"abcdef");

    let outside = root.join("documents/Tcode/secret.txt");
    std::fs::write(&outside, "secret").unwrap();
    assert!(write(&outside, 6, b"!").is_err());
    assert!(
        pipe.query(Query::DiscardUpload {
            session_id: session_id.clone(),
            path: outside.clone(),
        })
        .is_err()
    );
    assert_eq!(std::fs::read(&outside).unwrap(), b"secret");
    for bad in [
        Query::BeginUpload {
            session_id: "no-such-thread".into(),
            name: "a".into(),
            size: 1,
        },
        Query::BeginUpload {
            session_id: session_id.clone(),
            name: "a".into(),
            size: tcode_core::attachments::MAX_UPLOAD_BYTES + 1,
        },
    ] {
        assert!(pipe.query(bad).is_err());
    }

    let discarded = begin("discarded.txt");
    assert_eq!(
        pipe.query(Query::DiscardUpload {
            session_id: session_id.clone(),
            path: discarded.clone(),
        }),
        Ok(QueryResponse::UploadDiscarded)
    );
    assert!(!discarded.parent().unwrap().exists());

    pipe.cmd(Command::DeleteSession {
        session_id: session_id.clone(),
        remove_worktree: false,
    });
    assert!(
        !today.join("uploads").join(&session_id).exists(),
        "the thread's uploads leave with it"
    );
    assert!(today.is_dir(), "quick threads work in the day's folder");
    pipe.shutdown();
}

#[test]
fn a_draft_holding_text_is_kept_and_the_next_new_thread_is_another() {
    let dir = TempDir::new("drafts");
    let root = dir.path();
    let project_root = root.join("project");
    std::fs::create_dir_all(&project_root).unwrap();
    let spawn = || {
        spawn_host(
            SessionStore::open_at(root.join("data")).unwrap(),
            HostServices {
                clock: clock(),
                ..HostServices::default()
            },
        )
        .unwrap()
    };
    let host = spawn();
    let link = host.link();
    let CommandResponse::ProjectId(Some(project_id)) = link
        .command_blocking(cmd::create_project(project_root.clone()))
        .unwrap()
    else {
        panic!("expected project id");
    };
    let start = |link: &HostLink| {
        let CommandResponse::SessionId(Some(id)) = link
            .command_blocking(Command::StartDraft {
                project_id: project_id.clone(),
                cwd: project_root.clone(),
            })
            .unwrap()
        else {
            panic!("expected session id");
        };
        id
    };
    let type_text = |link: &HostLink, id: &str, text: &str| {
        link.command_blocking(Command::SetDraftText {
            session_id: id.into(),
            text: text.into(),
        })
        .unwrap();
    };
    let listed = |link: &HostLink, events: &async_channel::Receiver<EventEnvelope>| {
        let index = Subscription::new(Topic::Index);
        link.subscribe(index.clone()).unwrap();
        let snapshot = super::tests::next_event(events, |e| {
            matches!(&e.event, ServerEvent::IndexSnapshot(_))
        });
        link.unsubscribe(index).unwrap();
        let ServerEvent::IndexSnapshot(snapshot) = snapshot.event else {
            unreachable!()
        };
        let mut drafts: Vec<_> = snapshot
            .sessions
            .into_iter()
            .map(|meta| (meta.id, meta.draft_text))
            .collect();
        drafts.sort();
        drafts
    };

    let first = start(&link);
    assert_eq!(start(&link), first, "nothing typed: the same page");
    link.subscribe(Subscription::new(status_topic(&first)))
        .unwrap();
    let index = Subscription::new(Topic::Index);
    let events = link.events();
    link.subscribe(index.clone()).unwrap();
    type_text(&link, &first, "half a thought");
    super::tests::next_event(&events, |event| {
        matches!(
            &event.event,
            ServerEvent::IndexUpsertSession(meta)
                if meta.id == first && meta.draft_text.as_deref() == Some("half a thought")
        )
    });
    link.unsubscribe(index).unwrap();
    let second = start(&link);
    assert_ne!(second, first);
    link.subscribe(Subscription::new(status_topic(&second)))
        .unwrap();
    type_text(&link, &second, "another");
    type_text(&link, &second, "  ");
    assert_eq!(start(&link), second, "emptied: the new thread page again");
    link.unsubscribe(Subscription::new(status_topic(&first)))
        .unwrap();
    link.unsubscribe(Subscription::new(status_topic(&second)))
        .unwrap();
    type_text(&link, &second, "");
    let expected = [(first.clone(), Some("half a thought".to_string()))];
    assert_eq!(listed(&link, &events), expected);
    host.shutdown_blocking().unwrap();

    let host = spawn();
    let link = host.link();
    let events = link.events();
    assert_eq!(listed(&link, &events), expected);
    let delete = || {
        link.command_blocking(Command::DeleteSession {
            session_id: first.clone(),
            remove_worktree: false,
        })
        .unwrap();
    };
    delete();
    assert_eq!(listed(&link, &events), []);
    link.command_blocking(Command::RestoreDraft {
        session_id: first.clone(),
    })
    .unwrap();
    assert_eq!(listed(&link, &events), expected);
    delete();
    assert_eq!(listed(&link, &events), []);
    host.shutdown_blocking().unwrap();
}

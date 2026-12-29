use super::*;

#[test]
fn a_worktree_draft_starts_from_the_picked_base() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-worktree-picked-base");
    let repo = test_store.root().join("repo");
    init_git_repo(&repo);
    run_git(&repo, &["switch", "-c", "feature"]).unwrap();
    std::fs::write(repo.join("feature.txt"), "feature\n").unwrap();
    run_git(&repo, &["add", "feature.txt"]).unwrap();
    run_git(&repo, &["commit", "-m", "feature"]).unwrap();
    run_git(&repo, &["switch", "main"]).unwrap();
    let project = Project::from_root(repo.clone());
    test_store.upsert_project(&project).unwrap();
    let (state, providers) = played_host(cx, &test_store);

    let Ok(CommandResponse::SessionId(Some(session_id))) = state.command(
        cx,
        Command::StartDraft {
            project_id: project.id.clone(),
            cwd: repo.clone(),
        },
    ) else {
        panic!("draft not started");
    };
    for cmd in [
        Command::SetDraftWorkspace {
            session_id: session_id.clone(),
            mode: WorkspaceMode::NewWorktree {
                base: "feature".into(),
            },
        },
        Command::SendTurn {
            session_id: session_id.clone(),
            text: "build on the feature".into(),
            attachment_paths: Vec::new(),
        },
    ] {
        state.cmd_ok(cx, cmd);
    }
    let started = providers.started(cx, 0);
    started.next_turn(cx);

    let cwd = started.options.cwd;
    assert_ne!(cwd, repo);
    assert_eq!(
        std::fs::read_to_string(cwd.join("feature.txt")).unwrap(),
        "feature\n"
    );
    state.read(|s| {
        let base = s.find_meta(&session_id).unwrap().worktree.map(|w| w.base);
        assert_eq!(base.as_deref(), Some("feature"));
    });
    remove_git_worktree(&repo, &cwd).unwrap();
}

#[test]
fn a_thread_moves_into_a_worktree_of_its_projects_repository() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-move-into-worktree");
    let repo = test_store.root().join("repo");
    init_git_repo(&repo);
    write_files(&repo, &[("sub/tracked.txt", "sub\n")]);
    run_git(&repo, &["add", "sub"]).unwrap();
    run_git(&repo, &["commit", "-m", "sub"]).unwrap();
    let outside = test_store.root().join("outside-worktree");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "elsewhere",
            outside.to_str().unwrap(),
        ],
    )
    .unwrap();
    for path in [
        outside.join("app"),
        outside.join("other"),
        test_store.root().join("unrelated"),
    ] {
        std::fs::create_dir_all(path).unwrap();
    }
    let project = Project::from_root(repo.clone());
    let sub_project = Project::from_root(repo.join("sub"));
    test_store.upsert_project(&project).unwrap();
    test_store.upsert_project(&sub_project).unwrap();
    for (id, p, cwd) in [
        ("thread", &project, repo.clone()),
        ("sub-thread", &sub_project, repo.join("sub")),
    ] {
        stored_thread(&test_store, id, ProviderKind::ClaudeCode, &cwd, |m| {
            m.project_id = Some(p.id.clone())
        });
    }
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));
    let move_to = |thread: &str, p: &Project, cwd: PathBuf| Command::MoveSession {
        session_id: thread.into(),
        project_id: p.id.clone(),
        cwd: Some(cwd),
    };

    assert_eq!(
        state
            .command(
                cx,
                move_to("thread", &project, test_store.root().join("unrelated"))
            )
            .unwrap_err()
            .code,
        "cwd_outside_project"
    );
    state.cmd_ok(cx, move_to("thread", &project, outside.join("app")));
    state.read(|s| assert_eq!(s.find_meta("thread").unwrap().cwd, outside.join("app")));

    for cwd in [outside.join("other"), repo] {
        assert_eq!(
            state
                .command(cx, move_to("sub-thread", &sub_project, cwd))
                .unwrap_err()
                .code,
            "cwd_outside_project"
        );
    }
    state.cmd_ok(cx, move_to("sub-thread", &sub_project, outside.join("sub")));
    state.read(|s| assert_eq!(s.find_meta("sub-thread").unwrap().cwd, outside.join("sub")));
}

#[test]
fn a_lead_can_release_its_subagents_idle_worktree_without_losing_the_conversation() {
    let cx = &mut TestAppContext::default();
    let root =
        std::env::temp_dir().join(format!("tcode-dispatch-worktree-{}", uuid::Uuid::new_v4()));
    init_git_repo(&root);

    let test_store = TestStore::new("tcode-dispatch-worktree-data");
    let data_worktrees = test_store.root().join("worktrees");
    let project = Project::from_root(root.clone());
    test_store.upsert_project(&project).unwrap();
    stored_thread(&test_store, "parent", ProviderKind::Codex, &root, |p| {
        p.project_id = Some(project.id.clone())
    });
    stored_thread(&test_store, "unrelated", ProviderKind::Codex, &root, |m| {
        m.project_id = Some(project.id.clone())
    });
    let (state, providers) = controlled_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let lead = first_turn(&state, cx, &providers, "parent", 0);
    let response = lead
        .control(
            cx,
            "start_thread",
            serde_json::json!({
                "workspace": "worktree", "subagent": true, "provider": "codex",
                "model": "gpt-6.1-sol", "title": "Isolated child", "message": "Inspect the workspace", "request_id": "isolated",
            }),
        )
        .unwrap();

    let child_id = response["thread_id"].as_str().unwrap().to_string();
    let expected_branch = format!("tcode/{child_id}");
    let expected_path = PathBuf::from(response["cwd"].as_str().unwrap());
    assert!(expected_path.starts_with(&data_worktrees) && expected_path.ends_with(&child_id));
    assert_eq!(response["worktree_branch"], expected_branch);
    cx.run_until_seen(|v| v.session(&child_id).is_some());
    {
        let child = cx.seen().session(&child_id).unwrap();
        assert_eq!(child.parent_session_id.as_deref(), Some("parent"));
        assert_eq!(child.cwd, expected_path);
        assert_eq!(
            child.worktree.as_ref().map(|w| w.branch.as_str()),
            Some(expected_branch.as_str())
        );
    }
    let child = providers.started(cx, 1);
    assert_eq!(child.options.cwd, expected_path);
    state.open(cx, &child_id);
    child.start_turn(cx, "child-turn");
    let release = |cx: &mut TestAppContext| {
        lead.control(
            cx,
            "git",
            serde_json::json!({"thread_id": child_id, "op": "release_worktree"}),
        )
        .unwrap()
    };
    assert_eq!(release(cx)["outcome"], "skipped");
    child.play([
        ev::assistant("result", "Checked the workspace."),
        report_result_event("report", "Checked the workspace."),
        completed_turn("child-turn"),
    ]);
    child.fence(cx, &child_id);
    state.cmd_ok(
        cx,
        Command::SettleSession {
            session_id: child_id.clone(),
        },
    );

    let other = first_turn(&state, cx, &providers, "unrelated", 2);
    let refused = other
        .control(
            cx,
            "git",
            serde_json::json!({"thread_id": child_id, "op": "release_worktree"}),
        )
        .unwrap();
    assert_eq!(refused["outcome"], "skipped", "{refused}");

    let move_other = |cwd| Command::MoveSession {
        session_id: "unrelated".into(),
        project_id: project.id.clone(),
        cwd: Some(cwd),
    };
    other.play([completed_turn("turn")]);
    other.fence(cx, "unrelated");
    state.cmd_ok(cx, move_other(expected_path.clone()));
    assert_eq!(release(cx)["outcome"], "skipped");
    state.cmd_ok(cx, move_other(root.clone()));

    open_terminal_drawer(&state, cx, 4, &child_id);
    let terminal_id = state.read(|s| s.terminals_of(&child_id).unwrap().terminals[0].id);
    assert_eq!(release(cx)["outcome"], "skipped");
    state.cmd_ok(
        cx,
        Command::CloseTerminal {
            session_id: child_id.clone(),
            terminal_id,
        },
    );

    let pending = expected_path.join("untracked");
    std::fs::write(&pending, "retain").unwrap();
    assert_eq!(release(cx)["outcome"], "failed");
    assert_eq!(std::fs::read_to_string(&pending).unwrap(), "retain");
    assert_eq!(
        state.read(|s| s.find_meta(&child_id).unwrap().cwd),
        expected_path
    );
    std::fs::remove_file(&pending).unwrap();

    let reply =
        McpClient::connect_server(&lead.options, agent::McpRegistration::SERVER_NAME_CONTROL)
            .call_async(
                "git",
                serde_json::json!({"thread_id":child_id, "op":"release_worktree"}),
            );
    while state.read(|s| s.find_meta(&child_id).unwrap().cwd == expected_path) {
        if let Some(early) = cx.wait_for_host(reply.recv()) {
            panic!("release returned before switching directories: {early:?}");
        }
    }
    std::fs::write(&pending, "late edit").unwrap();
    let blocked = parse_mcp_reply(&cx.run_until_recv(&reply)).unwrap();
    assert_eq!(blocked["outcome"], "failed", "{blocked}");
    let saved_child = || {
        test_store
            .load_index()
            .unwrap()
            .into_iter()
            .find(|m| m.id == child_id)
            .unwrap()
    };
    let retained = saved_child();
    assert_eq!(retained.cwd, root);
    assert!(retained.worktree.is_none());
    assert!(
        retained
            .other_worktrees
            .iter()
            .any(|owned| owned.path == expected_path)
    );
    assert_eq!(release(cx)["outcome"], "failed");
    assert_eq!(std::fs::read_to_string(&pending).unwrap(), "late edit");
    std::fs::remove_file(pending).unwrap();
    let released = release(cx);
    assert_eq!(released["outcome"], "applied", "{released}");
    assert!(!expected_path.exists());
    let saved = saved_child();
    assert!(saved.worktree.is_none());
    assert!(saved.other_worktrees.is_empty());
    assert_eq!(saved.cwd, root);
    let history = Timeline::fold_events(test_store.read_events(&child_id).unwrap());
    assert!(history.entries.iter().any(|entry| matches!(
        &entry.content, EntryContent::Item(ItemContent::AssistantMessage { text, .. }) if text == "Checked the workspace."
    )));
    state.send(cx, &child_id, "Continue");
    assert_eq!(providers.started(cx, 3).options.cwd, root);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn orphan_sweep_leaves_worktrees_a_thread_works_in_or_the_user_kept() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-orphan-sweep");
    let store = (*test_store).clone();
    let repo = test_store.root().join("repo");
    init_git_repo(&repo);
    let owner = |id: &str| {
        let created = provision(&repo, id, None, store.root()).unwrap();
        let mut meta = SessionMeta::new(ProviderKind::Codex, created.path, None);
        meta.id = id.into();
        meta.worktree = Some(WorktreeInfo {
            root_project_path: repo.clone(),
            base: created.base,
            branch: created.branch,
        });
        meta
    };
    let (source, kept, orphan_wt, away) = (
        owner("source"),
        owner("kept"),
        owner("orphan"),
        owner("away"),
    );
    let orphan = orphan_wt.cwd;
    let mut fork = SessionMeta::new(ProviderKind::Codex, source.cwd.clone(), None);
    fork.id = "fork".into();
    let mut elsewhere = SessionMeta::new(ProviderKind::ClaudeCode, repo.clone(), None);
    elsewhere.id = "elsewhere".into();
    elsewhere
        .other_worktrees
        .push(tcode_core::project::OwnedWorktree {
            path: away.cwd.clone(),
            info: away.worktree.clone().unwrap(),
        });
    for meta in [&source, &kept, &fork, &elsewhere] {
        store.upsert_meta(meta).unwrap();
    }
    let state = cx.new_entity(TestClientState::new(store.clone()));
    state.dispatch_command(
        cx,
        1,
        Command::DeleteSession {
            session_id: "source".into(),
            remove_worktree: true,
        },
    );
    state.dispatch_command(
        cx,
        2,
        Command::DeleteSession {
            session_id: "kept".into(),
            remove_worktree: false,
        },
    );
    cx.run_until_parked();
    assert!(source.cwd.exists(), "fork still works in it");
    let abandoned = std::fs::FileTimes::new()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(2 * 60 * 60));
    for path in [&source.cwd, &kept.cwd, &orphan, &away.cwd] {
        std::fs::set_times(path, abandoned).unwrap();
    }

    let summary = cleanup_orphans(&store, std::time::SystemTime::now()).unwrap();
    assert_eq!(summary.removed, std::slice::from_ref(&orphan));
    assert!(!orphan.exists());
    for path in [&source.cwd, &kept.cwd, &away.cwd] {
        assert!(path.join("tracked.txt").exists());
    }
}

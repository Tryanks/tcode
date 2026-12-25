use super::*;

fn start_draft(state: &TestEntity, cx: &mut TestAppContext, name: &str, cwd: PathBuf) -> String {
    state.update(cx, |s, cx| s.start_draft(name.into(), cwd, cx));
    state.read(|s| s.selected.clone().expect("draft selected"))
}

fn status_of(state: &TestEntity, cx: &mut TestAppContext, session_id: &str) -> SessionStatus {
    state.subscribe(
        cx,
        Topic::SessionStatus {
            session_id: session_id.into(),
        },
    );
    cx.seen().status(session_id).clone()
}

fn leave_status(state: &TestEntity, cx: &mut TestAppContext, session_id: &str) {
    state.unsubscribe(
        cx,
        Topic::SessionStatus {
            session_id: session_id.into(),
        },
    );
}

#[test]
fn deleting_a_project_ends_the_terminal_its_draft_left_running() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-delete-project-draft");
    let root = test_store.root().clone();
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));
    let draft_id = start_draft(&state, cx, "doomed", root);
    open_terminal_drawer(&state, cx, 1, &draft_id);
    let terminals: Vec<_> = state.read(|s| {
        s.session_status_snapshot(&draft_id)
            .unwrap()
            .terminals
            .iter()
            .map(|t| t.id)
            .collect()
    });
    assert!(!terminals.is_empty());
    state.update(cx, |s, cx| s.host.park_active(&draft_id, cx));
    state.read(|s| {
        for &id in &terminals {
            assert!(!s.terminal_handle(id).unwrap().exit().is_some());
        }
    });
    state.update(cx, |s, cx| s.host.delete_project("doomed", cx).detach());
    cx.run_until(|s| {
        terminals
            .iter()
            .all(|&id| s.terminal_handle(id).is_none_or(|h| h.exit().is_some()))
    });
}

#[test]
fn only_a_running_terminal_reopens_the_drawer_when_its_conversation_loads() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-terminal-restore");
    let id = stored_terminal_thread(&test_store);
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));

    status_of(&state, cx, &id);
    open_terminal_drawer(&state, cx, 2, &id);
    state.cmd_ok(
        cx,
        Command::NewTerminal {
            session_id: id.clone(),
        },
    );
    cx.run_until(|s| {
        s.resident(&id)
            .is_some_and(|t| t.terminal_workspace.terminals.len() == 2)
    });
    state.cmd_ok(
        cx,
        Command::SetTerminalHeight {
            session_id: id.clone(),
            height: 320.,
        },
    );
    let left = status_of(&state, cx, &id).terminals;
    leave_status(&state, cx, &id);

    let status = status_of(&state, cx, &id);
    assert!(status.terminal_open);
    assert_eq!(status.terminal_height, 320.);
    assert_eq!(
        status.terminals.iter().map(|t| t.id).collect::<Vec<_>>(),
        left.iter().map(|t| t.id).collect::<Vec<_>>()
    );

    for (req, terminal) in (8..).zip(&left) {
        let exit = Command::TerminalInput {
            terminal_id: terminal.id,
            bytes: b"exit\r".to_vec(),
        };
        state.dispatch_command(cx, req, exit);
    }
    cx.run_until(|s| {
        left.iter()
            .all(|t| s.terminal_handle(t.id).is_some_and(|h| h.exit().is_some()))
    });
    leave_status(&state, cx, &id);
    let status = status_of(&state, cx, &id);
    assert_drawer_closed_without_terminals(&state, &status);
}

#[test]
fn closing_the_last_terminal_forgets_the_drawer() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-terminal-close-last");
    let id = stored_terminal_thread(&test_store);
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));

    status_of(&state, cx, &id);
    open_terminal_drawer(&state, cx, 2, &id);
    state.cmd_ok(
        cx,
        Command::SetTerminalHeight {
            session_id: id.clone(),
            height: 320.,
        },
    );
    let terminal_id = status_of(&state, cx, &id).terminals[0].id;
    state.cmd_ok(
        cx,
        Command::CloseTerminal {
            session_id: id.clone(),
            terminal_id,
        },
    );
    let status = status_of(&state, cx, &id);
    assert_drawer_closed_without_terminals(&state, &status);

    leave_status(&state, cx, &id);
    let status = status_of(&state, cx, &id);
    assert_drawer_closed_without_terminals(&state, &status);
}

#[test]
fn a_drafts_terminal_starts_in_its_project_directory() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-terminal-open");
    let project_cwd = test_store.root().join("project");
    std::fs::create_dir_all(&project_cwd).unwrap();
    let state = cx.new_entity(TestClientState::new((*test_store).clone()));
    let draft_id = start_draft(&state, cx, "terminal-project", project_cwd.clone());
    open_terminal_drawer(&state, cx, 1, &draft_id);

    state.read(|s| {
        let workspace = &s.resident(&draft_id).unwrap().terminal_workspace;
        assert_eq!(workspace.terminals.len(), 1);
        assert!(s.session_status_snapshot(&draft_id).unwrap().terminal_open);
        assert_eq!(
            std::fs::canonicalize(workspace.terminals[0].terminal.working_directory()).unwrap(),
            std::fs::canonicalize(&project_cwd).unwrap()
        );
    });
}

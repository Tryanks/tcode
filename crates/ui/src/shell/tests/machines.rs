use super::*;

const START: &str = "start-on-b";

fn started_on_b() -> Vec<tcode_core::session::StoredEvent> {
    let call = agent::ItemContent::ToolCall {
        image_reads: Vec::new(),
        name: "mcp__tcode_control__start_thread_on_machine".into(),
        input: serde_json::json!({
            "machine": "host-b", "project_id": "project-b", "provider": "codex",
            "title": "agent", "message": "Survey the parser.", "subagent": true, "request_id": "start-1"
        }),
        output: Some(r#"{"thread_id":"agent","link":"tcode-thread://agent@host-b","created":true,"title":"agent","subagent":true,"machine":{"id":"host-b","name":"host-b"}}"#.into()),
        status: agent::ItemStatus::Completed,
        family: None,
        workflow: None,
    };
    vec![
        turn_start("turn-1").into(),
        agent::AgentEvent::ItemCompleted(item(START, call)).into(),
        turn_done("turn-1").into(),
    ]
}

#[test]
fn an_agent_elsewhere_stands_as_its_machine_says_and_out_of_reach_once_unlinked() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::agents_panel::Agents;
    use crate::store::SubThreadState;
    use tcode_core::control::{RemoteChild, RemoteChildState};
    use tcode_core::settlement::AgentExecution;
    reduce_motion(cx);
    let (shell, hosts, _client, cx) = mount_workspace(cx, two_hosts(), Default::default(), 1200.);
    let (key_a, key_b) = (remote("host-a"), remote("host-b"));
    let (a, b) = (
        store_on(&shell, "host-a", cx),
        store_on(&shell, "host-b", cx),
    );
    hosts[&key_a].come_up(&a, Vec::new(), None, cx);
    hosts[&key_b].come_up(&b, Vec::new(), None, cx);
    let mut lead = codex_meta(PANES_CWD, "lead", 0);
    lead.remote_children = vec![RemoteChild {
        machine: "host-b".into(),
        thread_id: "agent".into(),
        title: "agent".into(),
        request_id: "start-1".into(),
        subagent: true,
        state: RemoteChildState::Running,
        updated_at: 1,
        pending: None,
        report_taken: None,
        report_taken_unsent: false,
        turn: None,
        heard: Vec::new(),
        reach: None,
    }];
    hosts[&key_a].host.send([ev_index(vec![lead], Vec::new())]);
    let at_rest = |execution| {
        let mut summary = tcode_protocol::IndexSummary::default();
        summary.activity.insert(
            "agent".into(),
            tcode_protocol::SessionActivity {
                agent: Some(tcode_protocol::AgentStatus {
                    execution,
                    delivery: tcode_core::settlement::AgentDelivery::Running,
                    report: tcode_core::settlement::AgentReport::Expected,
                    run_started_at: None,
                    run_completed_at: None,
                }),
                ..crate::test_client::session_activity()
            },
        );
        (
            Topic::Index,
            ServerEvent::IndexSnapshot(IndexSnapshot {
                summary,
                sessions: vec![codex_meta(PANES_CWD, "agent", 0)],
                projects: Vec::new(),
            }),
        )
    };
    hosts[&key_b].host.send([at_rest(AgentExecution::Finished)]);
    serve_status(&hosts[&key_a].host, "lead", false);
    hosts[&key_a].host.send1(
        Topic::SessionEvents {
            session_id: "lead".into(),
        },
        snapshot(1, started_on_b()),
    );
    store_show(&a, "lead", cx);
    await_loaded(&shell, "lead", cx);
    settle(cx);
    let standing = |cx: &mut Driver| {
        a.read_with(cx, |s, cx| {
            Agents::of(s, "lead", cx)
                .lines()
                .into_iter()
                .map(|l| (l.key, l.state))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        standing(cx),
        [("agent@host-b".to_owned(), SubThreadState::Stalled)]
    );
    assert!(bound(format!("thread-card-{START}").leak(), cx));
    assert!(!bound(format!("thread-card-notes-{START}").leak(), cx));

    hosts[&key_b]
        .host
        .send([at_rest(AgentExecution::Interrupted)]);
    cx.flush();
    settle(cx);
    assert_eq!(
        standing(cx),
        [("agent@host-b".to_owned(), SubThreadState::Interrupted)]
    );

    hosts[&key_b]
        .host
        .states
        .try_send(tcode_client::ConnectionState::Reconnecting {
            attempt: 1,
            reason: None,
        })
        .unwrap();
    cx.flush();
    settle(cx);
    assert_eq!(
        standing(cx),
        [("agent@host-b".to_owned(), SubThreadState::Unreachable)]
    );
    assert!(bound(format!("thread-card-notes-{START}").leak(), cx));
}

#[test]
fn a_remote_childs_approval_is_answered_on_the_leads_card_unless_its_machine_only_lets_view() {
    let cx = &mut crate::test_frames::TestPage::new();
    use tcode_core::control::{RemoteChild, RemoteChildState};
    reduce_motion(cx);
    for view_only in [false, true] {
        let (shell, hosts, _client, cx) =
            mount_workspace(cx, two_hosts(), Default::default(), 1200.);
        let (key_a, key_b) = (remote("host-a"), remote("host-b"));
        let (a, b) = (
            store_on(&shell, "host-a", cx),
            store_on(&shell, "host-b", cx),
        );
        hosts[&key_a].come_up(&a, Vec::new(), None, cx);
        hosts[&key_b].come_up_as(&b, Vec::new(), None, view_only, cx);
        let mut lead = codex_meta(PANES_CWD, "lead", 0);
        lead.remote_children = vec![RemoteChild {
            machine: "host-b".into(),
            thread_id: "agent".into(),
            title: "agent".into(),
            request_id: "start-1".into(),
            subagent: true,
            state: RemoteChildState::Running,
            updated_at: 1,
            pending: None,
            report_taken: None,
            report_taken_unsent: false,
            turn: None,
            heard: Vec::new(),
            reach: None,
        }];
        hosts[&key_a].host.send([ev_index(vec![lead], Vec::new())]);
        let mut summary = tcode_protocol::IndexSummary::default();
        summary.activity.insert(
            "agent".into(),
            tcode_protocol::SessionActivity {
                waiting_for_approval: true,
                ..crate::test_client::session_activity()
            },
        );
        hosts[&key_b].host.send([(
            Topic::Index,
            ServerEvent::IndexSnapshot(IndexSnapshot {
                summary,
                sessions: vec![codex_meta(PANES_CWD, "agent", 0)],
                projects: Vec::new(),
            }),
        )]);
        serve_status(&hosts[&key_a].host, "lead", false);
        let mut events = started_on_b();
        events.push(
            user_done(
                "ask",
                "[orchestrate] thread agent@host-b (\"agent\") is waiting for approval: command `ls` (approval_id: ask-1). Native options: []. The user answers in the child thread.",
            )
            .into(),
        );
        hosts[&key_a].host.send1(
            Topic::SessionEvents {
                session_id: "lead".into(),
            },
            snapshot(1, events),
        );
        store_show(&a, "lead", cx);
        await_loaded(&shell, "lead", cx);
        settle(cx);
        let mut child =
            crate::test_client::session_status("agent", std::path::Path::new(PANES_CWD));
        child.pending_approvals = vec![agent::ApprovalRequest::new(
            "ask-1",
            None,
            agent::ApprovalKind::ExecCommand {
                command: "ls".into(),
                cwd: None,
                description: None,
            },
            vec![agent::ApprovalOption::new(
                "allow",
                "Allow",
                agent::ApprovalOptionKind::AllowOnce,
            )],
        )];
        hosts[&key_b].host.send([ev_status(child)]);
        cx.flush();
        settle(cx);
        let card = "orchestrate-callback-ask-0";
        let allow: &'static str = format!("callback-approval-{card}-option-allow").leak();
        if view_only {
            assert!(
                !bound(allow, cx),
                "a machine that only lets this device view it"
            );
            assert!(bound(format!("callback-card-elsewhere-{card}").leak(), cx));
            continue;
        }
        let _ = sent(&hosts[&key_b].host);
        click(allow, cx);
        assert!(sent(&hosts[&key_b].host).iter().any(|payload| matches!(
            payload,
            ClientPayload::Command(Command::RespondApproval { session_id, request_id, .. })
                if session_id == "agent" && request_id == "ask-1"
        )));
        assert!(sent(&hosts[&key_a].host).iter().all(|payload| !matches!(
            payload,
            ClientPayload::Command(Command::RespondApproval { .. })
        )));
    }
}

#[test]
fn a_link_to_a_machine_outside_the_scope_shows_it_and_then_the_thread() {
    let cx = &mut crate::test_frames::TestPage::new();
    reduce_motion(cx);
    let (shell, hosts, _client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false), saved_machine("nas", true)],
        scoped(host_scope("solo")),
        1200.,
    );
    let solo = store_on(&shell, "solo", cx);
    let solo_host = &hosts[&remote("solo")].host;
    hosts[&remote("solo")].come_up(&solo, Vec::new(), None, cx);
    solo_host.send([ev_index(vec![codex_meta(PANES_CWD, "near", 1)], Vec::new())]);
    serve_status(solo_host, "near", false);
    solo_host.send([ev_snap(
        "near",
        1,
        vec![
            turn_start("turn-1"),
            msg_done("said", "It went to [@far](tcode-thread://far@nas)."),
            turn_done("turn-1"),
        ],
    )]);
    store_show(&solo, "near", cx);
    await_loaded(&shell, "near", cx);
    settle(cx);
    assert_eq!(view(&shell, cx).visible, [remote("solo")]);

    click("markdown-mention", cx);
    settle(cx);
    let nas = store_on(&shell, "nas", cx);
    hosts[&remote("nas")].come_up(&nas, Vec::new(), None, cx);
    hosts[&remote("nas")]
        .host
        .send([ev_index(vec![codex_meta(PANES_CWD, "far", 1)], Vec::new())]);
    serve_thread(&hosts[&remote("nas")].host, "far");
    cx.flush();
    settle(cx);
    assert_eq!(
        shell.read_with(cx, |s, cx| s.page_thread(cx)),
        Some(nas.read_with(cx, |s, _| s.thread_key("far")))
    );
    assert_eq!(view(&shell, cx).visible, [remote("nas")]);
}

fn asked(host: &MountedShell, wanted: impl Fn(&tcode_protocol::Query) -> bool) -> u64 {
    host.drain_observed();
    host.observed
        .borrow()
        .iter()
        .find_map(|message| match &message.payload {
            ClientPayload::Query(query) if wanted(query) => Some(message.id),
            _ => None,
        })
        .expect("the window asks the conversation's machine")
}

#[test]
fn a_bare_link_to_a_thread_that_stayed_behind_opens_on_the_machine_the_conversation_came_from() {
    let cx = &mut crate::test_frames::TestPage::new();
    reduce_motion(cx);
    let (shell, hosts, _client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false), saved_machine("nas", true)],
        Default::default(),
        1200.,
    );
    let solo = store_on(&shell, "solo", cx);
    let solo_host = &hosts[&remote("solo")].host;
    hosts[&remote("solo")].come_up(&solo, Vec::new(), None, cx);
    let mut near = codex_meta(PANES_CWD, "near", 1);
    near.lived_on = vec!["nas".into()];
    solo_host.send([ev_index(vec![near], Vec::new())]);
    serve_status(solo_host, "near", false);
    solo_host.send([ev_snap(
        "near",
        1,
        vec![
            turn_start("turn-1"),
            msg_done(
                "said",
                "Before the move it read [@far](tcode-thread://far).",
            ),
            turn_done("turn-1"),
        ],
    )]);
    store_show(&solo, "near", cx);
    await_loaded(&shell, "near", cx);
    settle(cx);

    click("markdown-mention", cx);
    settle(cx);
    let family = asked(
        solo_host,
        |query| matches!(query, tcode_protocol::Query::ThreadFamily { session_id } if session_id == "far"),
    );
    answer_query(
        solo_host,
        family,
        Err(tcode_protocol::ProtocolError::new(
            "thread_not_found",
            "no thread far",
        )),
    );
    settle(cx);
    let moved = asked(
        solo_host,
        |query| matches!(query, tcode_protocol::Query::MovedThread { thread_id } if thread_id == "far"),
    );
    answer_query(
        solo_host,
        moved,
        Ok(tcode_protocol::QueryResponse::MovedThread(None)),
    );
    settle(cx);
    assert!(linked(&shell, cx).contains(&remote("nas")));
    let nas = store_on(&shell, "nas", cx);
    hosts[&remote("nas")].come_up(&nas, Vec::new(), None, cx);
    hosts[&remote("nas")]
        .host
        .send([ev_index(vec![codex_meta(PANES_CWD, "far", 1)], Vec::new())]);
    serve_thread(&hosts[&remote("nas")].host, "far");
    cx.flush();
    settle(cx);
    assert_eq!(
        shell.read_with(cx, |s, cx| s.page_thread(cx)),
        Some(nas.read_with(cx, |s, _| s.thread_key("far")))
    );
}

#[test]
fn a_project_link_from_before_the_move_names_the_project_it_became() {
    let cx = &mut crate::test_frames::TestPage::new();
    reduce_motion(cx);
    let (shell, hosts, _client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false)],
        Default::default(),
        1200.,
    );
    let solo = store_on(&shell, "solo", cx);
    hosts[&remote("solo")].come_up(&solo, Vec::new(), None, cx);
    let mut app = crate::test_client::project_at("solo-app", std::path::Path::new(PANES_CWD));
    app.name = "Ledger".into();
    app.former_ids = vec!["nas-app".into()];
    hosts[&remote("solo")]
        .host
        .send([ev_index(Vec::new(), vec![app])]);
    settle(cx);
    let before_the_move = tcode_core::mention::MentionRef::Project {
        id: "nas-app".into(),
        machine: None,
    };
    let named = cx.update(|_, cx| crate::mention_chip::detail(&before_the_move, Some(&solo), cx));
    assert_eq!(named, "Ledger");
}

fn closed_to_the_group(id: &str, revision: u64) -> tcode_client::pairing::PairedHost {
    let mut host = saved_machine(id, true);
    host.paired = false;
    host.groups[0].hidden = Some(tcode_client::pairing::HiddenClaim {
        hidden: tcode_protocol::Hidden::FromGroup,
        revision,
    });
    host
}

#[test]
fn a_link_to_a_machine_closed_to_the_group_or_hidden_here_says_so_and_opens_nothing() {
    let cx = &mut crate::test_frames::TestPage::new();
    reduce_motion(cx);
    let mut hidden = scoped(host_scope("solo"));
    hidden.workspace.as_mut().unwrap().hidden = vec!["nas".into()];
    for (nas, preferences) in [
        (closed_to_the_group("nas", 2), Default::default()),
        (saved_machine("nas", true), hidden),
    ] {
        let (shell, hosts, _client, cx) = mount_workspace(
            cx,
            vec![saved_machine("solo", false), nas],
            preferences,
            1200.,
        );
        let solo = store_on(&shell, "solo", cx);
        let solo_host = &hosts[&remote("solo")].host;
        hosts[&remote("solo")].come_up(&solo, Vec::new(), None, cx);
        solo_host.send([ev_index(vec![codex_meta(PANES_CWD, "near", 1)], Vec::new())]);
        serve_status(solo_host, "near", false);
        solo_host.send([ev_snap(
            "near",
            1,
            vec![
                turn_start("turn-1"),
                msg_done("said", "It went to [@far](tcode-thread://far@nas)."),
                turn_done("turn-1"),
            ],
        )]);
        store_show(&solo, "near", cx);
        await_loaded(&shell, "near", cx);
        settle(cx);

        click("markdown-mention", cx);
        settle(cx);
        assert_eq!(linked(&shell, cx), [remote("solo")]);
        assert!(
            cx.update(|w, cx| w.has_notification::<crate::machines::WithheldMachine>(cx)),
            "the window says why the machine cannot be opened"
        );
    }
}

#[test]
fn a_project_link_to_a_machine_still_connecting_starts_its_thread_once_it_is_up() {
    let cx = &mut crate::test_frames::TestPage::new();
    reduce_motion(cx);
    let (shell, hosts, _client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false), saved_machine("nas", true)],
        Default::default(),
        1200.,
    );
    let solo = store_on(&shell, "solo", cx);
    let solo_host = &hosts[&remote("solo")].host;
    hosts[&remote("solo")].come_up(&solo, Vec::new(), None, cx);
    solo_host.send([ev_index(vec![codex_meta(PANES_CWD, "near", 1)], Vec::new())]);
    serve_status(solo_host, "near", false);
    solo_host.send([ev_snap(
        "near",
        1,
        vec![
            turn_start("turn-1"),
            msg_done("said", "It lives in [@Ledger](tcode-project://ledger@nas)."),
            turn_done("turn-1"),
        ],
    )]);
    store_show(&solo, "near", cx);
    await_loaded(&shell, "near", cx);
    settle(cx);

    click("markdown-mention", cx);
    settle(cx);
    click("menu-item-1", cx);
    settle(cx);
    let nas = store_on(&shell, "nas", cx);
    let projects = ["ledger", "other"]
        .map(|id| crate::test_client::project_at(id, std::path::Path::new(PANES_CWD)))
        .to_vec();
    hosts[&remote("nas")].come_up(&nas, projects, Some("other"), cx);
    cx.flush();
    settle(cx);
    assert!(
        sent(&hosts[&remote("nas")].host).iter().any(|payload| matches!(
            payload,
            ClientPayload::Command(Command::StartDraft { project_id, .. }) if project_id == "ledger"
        )),
        "a thread is started in the linked project once its machine is open"
    );
}

#[test]
fn a_mention_of_another_machines_project_names_that_machine_on_its_chip() {
    let cx = &mut crate::test_frames::TestPage::new();
    reduce_motion(cx);
    let (shell, hosts, _client, cx) = mount_workspace(
        cx,
        vec![saved_machine("solo", false), saved_machine("nas", true)],
        Default::default(),
        1200.,
    );
    let solo = store_on(&shell, "solo", cx);
    let solo_host = &hosts[&remote("solo")].host;
    hosts[&remote("solo")].come_up(&solo, Vec::new(), None, cx);
    solo_host.send([ev_index(vec![codex_meta(PANES_CWD, "near", 1)], Vec::new())]);
    serve_status(solo_host, "near", false);
    solo_host.send([ev_snap(
        "near",
        1,
        vec![
            turn_start("turn-1"),
            msg_done("said", "It lives in [@Ledger](tcode-project://ledger@nas)."),
            turn_done("turn-1"),
        ],
    )]);
    store_show(&solo, "near", cx);
    await_loaded(&shell, "near", cx);
    settle(cx);

    assert!(
        cx.bounds("mention-machine").is_some(),
        "a chip for a project on another machine names the machine beside its title"
    );
}

fn connection(
    hosts: &HashMap<HostKey, WorkspaceHost>,
    host: &str,
    state: tcode_client::ConnectionState,
    cx: &mut Driver,
) {
    hosts[&remote(host)].host.states.try_send(state).unwrap();
    cx.flush();
    settle(cx);
}

fn retrying(reason: tcode_client::ConnectionFailure) -> tcode_client::ConnectionState {
    tcode_client::ConnectionState::Reconnecting {
        attempt: 1,
        reason: Some(reason),
    }
}

#[test]
fn a_member_that_closes_itself_to_the_group_leaves_until_it_opens_again() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    reduce_motion(cx);
    let members = ["host-a", "host-b"].map(|id| tcode_client::pairing::PairedHost {
        paired: false,
        ..saved_machine(id, true)
    });
    let (shell, hosts, client, cx) =
        mount_workspace(cx, members.to_vec(), Default::default(), 390.);
    for host in ["host-a", "host-b"] {
        hosts[&remote(host)].come_up(&store_on(&shell, host, cx), Vec::new(), None, cx);
    }
    connection(
        &hosts,
        "host-a",
        retrying(tcode_client::ConnectionFailure::AccessClosed),
        cx,
    );
    assert_eq!(
        pane_hosts(&shell, cx),
        [remote("host-a")],
        "a refused connection closes no pane"
    );

    let hear = |host: tcode_client::pairing::PairedHost, cx: &mut Driver| {
        let mut hosts = client.load_hosts().unwrap();
        let known = hosts.iter_mut().find(|known| known.host_id == host.host_id);
        known.unwrap().enter_group(host.groups[0].clone());
        client.save_hosts(hosts);
        cx.flush();
        settle(cx);
    };
    hear(closed_to_the_group("host-a", 2), cx);
    assert_eq!(linked(&shell, cx), [remote("host-b")]);
    assert_eq!(pane_hosts(&shell, cx), [remote("host-b")]);
    hear(closed_to_the_group("host-b", 2), cx);
    assert!(bound("no-hosts", cx));

    let _again = WorkspaceHost::offer(&client, "host-a", cx);
    let mut open = closed_to_the_group("host-a", 3);
    open.groups[0].hidden.as_mut().unwrap().hidden = tcode_protocol::Hidden::No;
    hear(open, cx);
    assert_eq!(view(&shell, cx).visible, [remote("host-a")]);
}

#[test]
fn a_machine_paired_here_answers_for_itself_whatever_its_groups_heard() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _g = locale();
    reduce_motion(cx);
    let paired = ["host-a", "host-b"].map(|id| tcode_client::pairing::PairedHost {
        paired: true,
        ..closed_to_the_group(id, 2)
    });
    let (shell, mut hosts, client, cx) =
        mount_workspace(cx, paired.to_vec(), Default::default(), 1200.);
    let both = ["host-a", "host-b"].map(remote);
    for host in ["host-a", "host-b"] {
        hosts[&remote(host)].come_up(&store_on(&shell, host, cx), Vec::new(), None, cx);
    }
    assert_eq!(linked(&shell, cx), both);
    let offered: Vec<_> = view(&shell, cx)
        .choices
        .into_iter()
        .map(|choice| choice.scope)
        .collect();
    assert_eq!(
        offered,
        [
            tcode_client::host::WorkspaceScope::All,
            host_scope("host-a"),
            host_scope("host-b")
        ]
    );

    let refuse = |hosts: &HashMap<HostKey, WorkspaceHost>, cx: &mut Driver| {
        connection(
            hosts,
            "host-a",
            retrying(tcode_client::ConnectionFailure::AccessClosed),
            cx,
        );
        settle(cx);
    };
    refuse(&hosts, cx);
    assert_eq!(linked(&shell, cx), [remote("host-b")]);
    assert_eq!(pane_hosts(&shell, cx), [remote("host-b")]);

    let again = WorkspaceHost::offer(&client, "host-a", cx);
    let rename = |id: &str, cx: &mut Driver| {
        let mut saved = client.load_hosts().unwrap();
        let host = saved.iter_mut().find(|host| host.host_id == id).unwrap();
        host.name.push('!');
        client.save_hosts(saved);
        cx.flush();
        settle(cx);
    };
    rename("host-b", cx);
    assert_eq!(
        linked(&shell, cx),
        [remote("host-b")],
        "news of another machine asks it nothing"
    );
    rename("host-a", cx);
    assert_eq!(linked(&shell, cx), both, "news of it asks it again");

    hosts.insert(remote("host-a"), again);
    refuse(&hosts, cx);
    assert_eq!(linked(&shell, cx), [remote("host-b")]);
    let _again = WorkspaceHost::offer(&client, "host-a", cx);
    ws_upd(&shell, cx, |s, cx| s.go(Destination::Hosts, cx));
    settle(cx);
    click_settle("host-host-a-in-group", cx);
    assert_eq!(linked(&shell, cx), both, "choosing it asks it again");
    assert_eq!(view(&shell, cx).visible, [remote("host-a")]);
}

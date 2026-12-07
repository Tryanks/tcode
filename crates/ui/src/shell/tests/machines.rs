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
    };
    vec![
        turn_start("turn-1").into(),
        agent::AgentEvent::ItemCompleted(item(START, call)).into(),
        turn_done("turn-1").into(),
    ]
}

#[gpui::test]
fn an_agent_elsewhere_stands_as_its_machine_says_and_out_of_reach_once_unlinked(
    cx: &mut TestAppContext,
) {
    use crate::agents_panel::{AgentState, Agents};
    use tcode_core::control::{RemoteChild, RemoteChildState};
    use tcode_core::settlement::AgentExecution;
    cx.update(|cx| cx.set_reduce_motion(true));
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
    }];
    send_events(&hosts[&key_a].host, vec![ev_index(vec![lead], Vec::new())]);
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
    send_events(&hosts[&key_b].host, vec![at_rest(AgentExecution::Finished)]);
    serve_status(&hosts[&key_a].host, "lead", false);
    send_events(
        &hosts[&key_a].host,
        vec![(
            Topic::SessionEvents {
                session_id: "lead".into(),
            },
            snapshot(1, started_on_b()),
        )],
    );
    a.update(cx, |s, cx| s.show_thread("lead".into(), cx));
    await_loaded(&shell, "lead", cx);
    settle(cx);
    let standing = |cx: &mut VisualTestContext| {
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
        [(
            "agent@host-b".to_owned(),
            Some(AgentState::Execution(AgentExecution::Finished))
        )]
    );
    assert!(
        cx.debug_bounds(format!("thread-card-{START}").leak())
            .is_some()
    );
    assert!(
        cx.debug_bounds(format!("thread-card-notes-{START}").leak())
            .is_none()
    );

    send_events(
        &hosts[&key_b].host,
        vec![at_rest(AgentExecution::Interrupted)],
    );
    cx.run_until_parked();
    settle(cx);
    assert_eq!(
        standing(cx),
        [(
            "agent@host-b".to_owned(),
            Some(AgentState::Execution(AgentExecution::Interrupted))
        )]
    );

    hosts[&key_b]
        .host
        .states
        .try_send(tcode_client::ConnectionState::Reconnecting {
            attempt: 1,
            reason: None,
        })
        .unwrap();
    cx.run_until_parked();
    settle(cx);
    assert_eq!(
        standing(cx),
        [("agent@host-b".to_owned(), Some(AgentState::Unreachable))]
    );
    assert!(
        cx.debug_bounds(format!("thread-card-notes-{START}").leak())
            .is_some()
    );
}

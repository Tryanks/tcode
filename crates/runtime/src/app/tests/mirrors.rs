use super::*;
use agent::RunPlace;

fn in_phase(phase: u64) -> RunPlace {
    RunPlace {
        phase: Some(phase),
        ..RunPlace::default()
    }
}

fn queued_in_phase(phase: u64) -> RunPlace {
    RunPlace {
        queued: true,
        ..in_phase(phase)
    }
}

fn a_run(status: ItemStatus) -> ThreadItem {
    item::workflow_run("run", &["Dust", "Wax"], status)
}

fn run_agent(index: u64, label: &str, status: ItemStatus, place: RunPlace) -> ThreadItem {
    item::run_agent("run", index, label, status, place)
}

fn run_backgrounded() -> AgentEvent {
    AgentEvent::ItemBackgrounded {
        item_id: "run".into(),
        parent_item_id: None,
    }
}

fn a_leads_turn(
    cx: &mut TestAppContext,
    test_store: &TestStore,
) -> (TestEntity, Providers, Played) {
    stored_thread(
        test_store,
        "lead",
        ProviderKind::ClaudeCode,
        &test_store.root().join("lead"),
        |_| {},
    );
    let (state, providers) = played_host(cx, test_store);
    state.subscribe(cx, Topic::Index);
    let provider = first_turn(&state, cx, &providers, "lead", 0);
    (state, providers, provider)
}

#[test]
fn a_workflow_runs_agents_are_threads_directly_under_its_lead_once_they_run() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-workflow-run-threads");
    let (state, _providers, provider) = a_leads_turn(cx, &test_store);
    let threads = |view: &ClientView| {
        let mut threads: Vec<_> = view
            .sessions()
            .filter_map(|meta| {
                let holder = view.session(meta.parent_session_id.as_deref()?)?;
                let holder = holder.native_subagent.as_ref().unwrap_or(&holder.id);
                Some([meta.native_subagent.as_ref()?, holder, &meta.title].map(String::clone))
            })
            .collect();
        threads.sort();
        threads
    };

    provider.play([
        ev::started(a_run(ItemStatus::InProgress)),
        run_backgrounded(),
        ev::started(run_agent(
            1,
            "top shelf",
            ItemStatus::InProgress,
            in_phase(1),
        )),
        ev::started(run_agent(
            2,
            "bottom shelf",
            ItemStatus::InProgress,
            queued_in_phase(1),
        )),
        ev::started(run_agent(
            3,
            "table",
            ItemStatus::Completed,
            RunPlace {
                cached_from: Some("earlier:3".into()),
                ..in_phase(2)
            },
        )),
        ev::started(subagent_item(
            "toolu_look",
            Some("run:1"),
            "Explore",
            "Look behind it",
            ItemStatus::InProgress,
        )),
        completed_turn("turn"),
    ]);
    provider.fence(cx, "lead");
    assert_eq!(
        threads(cx.seen()),
        [
            ["run:1", "lead", "Dust: top shelf"],
            ["toolu_look", "run:1", "Explore: Look behind it"],
        ]
    );

    state.send(cx, "lead", "Meanwhile");
    provider.start_turn(cx, "turn-2");
    provider.play([
        AgentEvent::SessionMoved {
            from: test_store.root().join("lead"),
            to: test_store.root().join("lead-worktree"),
            parent_item_id: Some("run:2".into()),
        },
        ev::updated(run_agent(
            2,
            "bottom shelf",
            ItemStatus::InProgress,
            in_phase(1),
        )),
        ev::started(run_agent(
            4,
            "window",
            ItemStatus::InProgress,
            RunPlace::default(),
        )),
    ]);
    provider.fence(cx, "lead");
    assert_eq!(
        threads(cx.seen()),
        [
            ["run:1", "lead", "Dust: top shelf"],
            ["run:2", "lead", "Dust: bottom shelf"],
            ["run:4", "lead", "window"],
            ["toolu_look", "run:1", "Explore: Look behind it"],
        ]
    );
    let lead = cx.seen().timeline("lead");
    let on_the_run: Vec<_> = lead
        .subagents()
        .map(|agent| (agent.run, agent.id))
        .collect();
    assert_eq!(
        on_the_run,
        ["run:1", "run:2", "run:3", "run:4"].map(|id| (Some("run"), id))
    );

    let mut run_of = |native: &str| {
        let thread_id = cx.seen().mirror(native).unwrap().id.clone();
        let op = control_mcp::ControlOp::GetThread(control_mcp::GetThreadParams { thread_id });
        state.control_op(cx, "lead", op).unwrap()["lineage"]["workflow_run"].clone()
    };
    assert_eq!(run_of("run:1"), "run");
    assert_eq!(run_of("run:2"), "run");
    assert_eq!(run_of("toolu_look"), serde_json::Value::Null);
}

#[test]
fn a_run_is_one_background_task_and_its_lead_still_tells_it_after_it_ended() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-workflow-run-status");
    let (_state, _providers, provider) = a_leads_turn(cx, &test_store);
    let background = |tasks: Vec<agent::BackgroundTask>| {
        let count = tasks.len();
        [
            AgentEvent::BackgroundTaskList { tasks },
            AgentEvent::BackgroundTasksChanged { count },
        ]
    };
    let started = cx.now_millis();
    provider.play([
        ev::started(a_run(ItemStatus::InProgress)),
        run_backgrounded(),
        ev::started(run_agent(
            1,
            "top shelf",
            ItemStatus::InProgress,
            in_phase(1),
        )),
        ev::started(run_agent(
            2,
            "table",
            ItemStatus::InProgress,
            queued_in_phase(2),
        )),
    ]);
    provider.play(background(vec![agent::BackgroundTask {
        id: "task".into(),
        name: "Sweep the shelves".into(),
        kind: agent::BackgroundKind::Other,
        item_id: Some("run".into()),
        started_at: 1,
        started_reported: false,
    }]));
    provider.fence(cx, "lead");
    let working = |cx: &TestAppContext| cx.seen().activity("lead").unwrap().background;
    assert_eq!(
        working(cx),
        tcode_protocol::BackgroundActivity {
            tasks: 1,
            agents: 0
        }
    );

    cx.clock.advance(Duration::from_secs(5));
    let ended = cx.now_millis();
    let counted = RunPlace {
        tokens: Some(120),
        tool_calls: Some(2),
        ..in_phase(1)
    };
    let mut done = run_agent(1, "top shelf", ItemStatus::Completed, counted.clone());
    if let ItemContent::Subagent { summary, .. } = &mut done.content {
        *summary = Some("Clean".into());
    }
    provider.play([
        ev::completed(done),
        ev::completed(run_agent(
            2,
            "table",
            ItemStatus::Interrupted,
            queued_in_phase(2),
        )),
        ev::completed(a_run(ItemStatus::Interrupted)),
    ]);
    provider.play(background(Vec::new()));
    provider.fence(cx, "lead");
    assert!(working(cx).is_idle());

    let status = cx.seen().status("lead");
    let ItemContent::ToolCall {
        workflow: Some(workflow),
        ..
    } = a_run(ItemStatus::Interrupted).content
    else {
        unreachable!()
    };
    assert_eq!(
        status.workflow_runs,
        [tcode_protocol::WorkflowRunStatus {
            item_id: "run".into(),
            status: ItemStatus::Interrupted,
            started_at: Some(started),
            ended_at: Some(ended),
            workflow: *workflow,
        }]
    );
    let agents: Vec<_> = status
        .native_subagents
        .iter()
        .map(|agent| {
            assert_eq!(agent.run.as_deref(), Some("run"));
            assert_eq!(agent.preview, None);
            (
                agent.item_id.as_str(),
                agent.status,
                agent.place.clone().unwrap(),
                agent.started_at,
                agent.ended_at,
            )
        })
        .collect();
    assert_eq!(
        agents,
        [
            (
                "run:1",
                ItemStatus::Completed,
                counted,
                Some(started),
                Some(ended)
            ),
            (
                "run:2",
                ItemStatus::Interrupted,
                queued_in_phase(2),
                None,
                Some(ended)
            ),
        ]
    );
}

#[test]
fn a_workflow_run_and_its_open_agents_end_with_the_leads_process() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-workflow-run-process-death");
    let (state, _providers, provider) = a_leads_turn(cx, &test_store);
    provider.play([
        ev::started(a_run(ItemStatus::InProgress)),
        run_backgrounded(),
        ev::started(run_agent(
            1,
            "top shelf",
            ItemStatus::InProgress,
            in_phase(1),
        )),
        ev::started(run_agent(
            2,
            "table",
            ItemStatus::InProgress,
            queued_in_phase(2),
        )),
        completed_turn("turn"),
        AgentEvent::SessionClosed { reason: None },
    ]);
    cx.run_until_seen(|v| has_record(v, "lead", |e| matches!(e, AgentEvent::SessionClosed { .. })));
    let stopped = Some(ItemStatus::Interrupted);
    assert_eq!(item_status(cx.seen(), "lead", "run"), stopped);
    let lead = cx.seen().timeline("lead");
    let agents: Vec<_> = lead
        .subagents()
        .map(|agent| (agent.id, agent.content.status()))
        .collect();
    assert_eq!(agents, [("run:1", stopped), ("run:2", stopped)]);
    let thread = cx.seen().mirror("run:1").unwrap().id.clone();
    state.open(cx, &thread);
    assert!(matches!(
        &cx.seen().records(&thread).last().unwrap().event,
        AgentEvent::TurnCompleted {
            status: TurnStatus::Interrupted,
            ..
        }
    ));
}

#[test]
fn an_agents_thread_goes_on_after_the_lead_was_rewound_past_its_run() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-workflow-run-rewound");
    let (state, _providers, provider) = a_leads_turn(cx, &test_store);
    provider.play([
        AgentEvent::TurnCheckpoint {
            turn_id: "turn".into(),
            checkpoint_id: "prompt-1".into(),
        },
        ev::started(a_run(ItemStatus::InProgress)),
        run_backgrounded(),
        ev::started(run_agent(
            1,
            "top shelf",
            ItemStatus::InProgress,
            in_phase(1),
        )),
        completed_turn("turn"),
        AgentEvent::RewindCompleted {
            checkpoint_id: "prompt-1".into(),
            mode: agent::RewindMode::Conversation,
            prefill: None,
            prefill_attachments: Vec::new(),
            later_history: agent::LaterHistory::Truncated,
            files: None,
            incomplete: None,
            undo_token: None,
        },
        ev::completed(item::with_parent(
            item::assistant("answer", "Clean"),
            "run:1",
        )),
        ev::completed(run_agent(
            1,
            "top shelf",
            ItemStatus::Completed,
            in_phase(1),
        )),
    ]);
    provider.fence(cx, "lead");
    assert_eq!(cx.seen().timeline("lead").subagents().count(), 0);
    let ended = |e: &AgentEvent| matches!(e, AgentEvent::ItemCompleted(i) if i.id == "run:1");
    assert!(has_record(cx.seen(), "lead", ended));
    let thread = cx.seen().mirror("run:1").unwrap().id.clone();
    state.open(cx, &thread);
    assert!(has_record(
        cx.seen(),
        &thread,
        |e| matches!(e, AgentEvent::ItemCompleted(i) if i.id == "answer")
    ));
    assert!(!cx.seen().status(&thread).activity.turn_running);
}

#[test]
fn only_a_new_item_publishes_a_threads_latest_activity() {
    use tcode_core::session::LatestActivity;
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-latest-activity");
    stored_thread(
        &test_store,
        "child",
        ProviderKind::Codex,
        &test_store.root().join("child"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let provider = first_turn(&state, cx, &providers, "child", 0);
    cx.run_until_seen(|v| v.activity("child").is_some_and(|a| a.turn_running));
    cx.drain_outgoing();

    provider.play(std::iter::once(ev::started(item::reasoning("thought", ""))));
    provider.play((0..50).map(|_| ev::delta("thought", agent::DeltaKind::ReasoningText, "more")));
    provider.play([
        ev::started(item::cmd("first", "cargo test", ItemStatus::InProgress)),
        ev::delta("first", agent::DeltaKind::CommandOutput, "ok\n"),
        ev::started(item::cmd("second", "cargo test", ItemStatus::InProgress)),
        completed_turn("turn"),
    ]);
    cx.run_until_seen(|v| has_record(v, "child", is_turn_end));
    let published = published_activity(cx, "child");
    let (during, after) = published.split_at(2);
    assert_eq!(
        during,
        [
            Some(LatestActivity::Thinking),
            Some(LatestActivity::Command {
                text: "cargo test".into()
            })
        ]
    );
    assert!(
        !after.is_empty() && after.iter().all(Option::is_none),
        "{after:?}"
    );
}

#[test]
fn a_native_subagents_request_is_named_on_its_lead_until_answered() {
    use tcode_protocol::{AskingKind, SubagentAsking};
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-subagent-asking");
    stored_thread(
        &test_store,
        "lead",
        ProviderKind::ClaudeCode,
        &test_store.root().join("lead"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let provider = first_turn(&state, cx, &providers, "lead", 0);
    let approval = |id: &str, asker: &str| {
        AgentEvent::ApprovalRequested(agent::ApprovalRequest {
            id: id.into(),
            turn_id: None,
            parent_item_id: Some(asker.into()),
            kind: agent::ApprovalKind::ExecCommand {
                command: "cp a b".into(),
                cwd: None,
                description: None,
            },
            reason: None,
            blocked_path: None,
            options: vec![agent::ApprovalOption {
                id: "allow".into(),
                label: "Allow".into(),
                kind: agent::ApprovalOptionKind::AllowOnce,
            }],
        })
    };

    provider.play([
        ev::started(subagent_item(
            "spawn",
            None,
            "Explore",
            "Audit the routing",
            ItemStatus::InProgress,
        )),
        ev::started(subagent_item(
            "nested",
            Some("spawn"),
            "general-purpose",
            "Read the router",
            ItemStatus::InProgress,
        )),
        ev::started(a_run(ItemStatus::InProgress)),
        ev::started(run_agent(
            1,
            "top shelf",
            ItemStatus::InProgress,
            in_phase(1),
        )),
        approval("approval", "nested"),
        approval("run-approval", "run:1"),
        AgentEvent::UserInputRequested {
            request_id: "question".into(),
            parent_item_id: Some("spawn".into()),
            questions: Vec::new(),
            delivery: agent::UserInputDelivery::Blocking,
        },
    ]);
    let asking = |cx: &TestAppContext| cx.seen().activity("lead").unwrap().asking.clone();
    cx.run_until_seen(|v| v.activity("lead").unwrap().asking.len() == 3);
    assert_eq!(
        asking(cx),
        [
            SubagentAsking {
                item_id: "nested".into(),
                agent_type: "general-purpose".into(),
                description: "Read the router".into(),
                kind: AskingKind::Approval,
                run: None
            },
            SubagentAsking {
                item_id: "run:1".into(),
                agent_type: "workflow-subagent".into(),
                description: "top shelf".into(),
                kind: AskingKind::Approval,
                run: Some("run".into())
            },
            SubagentAsking {
                item_id: "spawn".into(),
                agent_type: "Explore".into(),
                description: "Audit the routing".into(),
                kind: AskingKind::Question,
                run: None
            },
        ]
    );

    for request_id in ["approval", "run-approval"] {
        state.cmd_ok(
            cx,
            Command::RespondApproval {
                session_id: "lead".into(),
                request_id: request_id.into(),
                decision: ApprovalDecision::Option("allow".into()),
            },
        );
    }
    cx.run_until_seen(|v| v.activity("lead").unwrap().asking.len() == 1);
    assert_eq!(asking(cx)[0].kind, AskingKind::Question);

    state.cmd_ok(
        cx,
        Command::RespondUserInput {
            session_id: "lead".into(),
            request_id: "question".into(),
            answers: serde_json::Map::new(),
        },
    );
    provider.play([AgentEvent::UserInputResolved {
        request_id: "question".into(),
        answers: serde_json::Map::new(),
    }]);
    cx.run_until_seen(|v| v.activity("lead").unwrap().asking.is_empty());
}

#[test]
fn provider_native_subagent_events_create_and_feed_read_only_mirror_session() {
    use tcode_core::session::LatestActivity;
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-native-subagent-mirror-test");
    stored_thread(
        &test_store,
        "parent",
        ProviderKind::Codex,
        &test_store.root().join("parent"),
        |m| {
            m.model = Some("gpt-test".into());
            m.option_selections = vec![ev::select("reasoningEffort", "high")];
        },
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let provider = first_turn(&state, cx, &providers, "parent", 0);
    let spawn = |description: &str, status, summary: Option<&str>, model: Option<&str>| {
        let it = ThreadItem::new(
            "spawn-1",
            ItemContent::Subagent {
                agent_type: "explorer".into(),
                description: description.into(),
                status,
                summary: summary.map(Into::into),
                model: model.map(Into::into),
                effort: model.map(|_| "low".into()),
                in_run: None,
            },
        );
        match (status, model) {
            (ItemStatus::InProgress, None) => ev::started(it),
            (ItemStatus::InProgress, Some(_)) => ev::updated(it),
            _ => ev::completed(it),
        }
    };
    let is_spawn = |e: &AgentEvent| matches!(e, AgentEvent::ItemUpdated(i) | AgentEvent::ItemCompleted(i) if i.id == "spawn-1");

    provider.play([spawn(
        "Inspect event routing\nand report",
        ItemStatus::InProgress,
        None,
        None,
    )]);
    cx.run_until_seen(|v| v.mirror("spawn-1").is_some());
    let mirror = cx.seen().mirror("spawn-1").unwrap().clone();
    assert_eq!(mirror.parent_session_id.as_deref(), Some("parent"));
    assert_eq!(mirror.title, "explorer: Inspect event routing");
    assert_eq!(mirror.option_selections[0].value, serde_json::json!("high"));
    assert_eq!(mirror.model.as_deref(), Some("gpt-test"));
    state.open(cx, &mirror.id);

    provider.play([ev::started(item::with_parent(
        item::cmd("child-cmd", "ls", ItemStatus::InProgress),
        "spawn-1",
    ))]);
    cx.run_until_seen(|v| {
        v.activity(&mirror.id).unwrap().latest_activity
            == Some(LatestActivity::Command { text: "ls".into() })
    });
    assert_eq!(
        cx.seen().activity("parent").unwrap().latest_activity,
        Some(LatestActivity::Subagent {
            description: "Inspect event routing and report".into()
        })
    );

    provider.play([spawn(
        "Inspect event routing",
        ItemStatus::InProgress,
        None,
        Some("child-model"),
    )]);
    cx.run_until_seen(|v| has_record(v, "parent", is_spawn));
    let status = cx.seen().status(&mirror.id);
    assert_eq!(status.requested_model.as_deref(), Some("child-model"));
    assert_eq!(
        status.provider_option_selections[0].value,
        serde_json::json!("low")
    );
    assert!(status.activity.turn_running);
    assert_eq!(
        cx.seen().status("parent").requested_model.as_deref(),
        Some("gpt-test")
    );

    provider.play([ev::completed(item::with_parent(
        item::assistant("child-answer", "routed transcript"),
        "spawn-1",
    ))]);
    provider.play([spawn(
        "Inspect event routing\nand report",
        ItemStatus::Completed,
        Some("routing verified"),
        None,
    )]);
    cx.run_until_seen(|v| {
        has_record(v, "parent", |e| {
            is_spawn(e) && matches!(e, AgentEvent::ItemCompleted(_))
        })
    });
    let answer = |t: &Timeline| {
        t.entries.iter().any(|e| matches!(&e.content, EntryContent::Item(ItemContent::AssistantMessage { text, .. }) if e.id == "child-answer" && text == "routed transcript"))
    };
    assert!(answer(&cx.seen().timeline(&mirror.id)));
    assert!(!cx.seen().status(&mirror.id).activity.turn_running);
    assert_eq!(
        cx.seen().activity(&mirror.id).unwrap().latest_activity,
        None
    );
    let parent = cx.seen().timeline("parent");
    assert!(!answer(&parent));
    assert!(parent.entries.iter().any(|e| matches!(&e.content, EntryContent::Item(ItemContent::Subagent { status: ItemStatus::Completed, summary: Some(s), .. }) if s == "routing verified")));

    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    state.open(cx, &mirror.id);
    state.open(cx, "parent");
    let reopened = cx.seen().session(&mirror.id).unwrap();
    assert_eq!(reopened.model.as_deref(), Some("child-model"));
    assert_eq!(
        reopened.option_selections[0].value,
        serde_json::json!("low")
    );
    assert!(has_record(
        cx.seen(),
        &mirror.id,
        |e| matches!(e, AgentEvent::ItemCompleted(ThreadItem { id, parent_item_id: None, .. }) if id == "child-answer")
    ));
    assert!(cx.seen().records("parent").iter().all(|s| match &s.event {
        AgentEvent::ItemStarted(i) | AgentEvent::ItemUpdated(i) | AgentEvent::ItemCompleted(i) =>
            i.parent_item_id.is_none(),
        _ => true,
    }));
}

#[test]
fn a_subagents_streamed_text_stays_out_of_the_parent_thread() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-opencode-subagent-deltas");
    stored_thread(
        &test_store,
        "parent",
        ProviderKind::OpenCode,
        &test_store.root().join("parent"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let (spawn, child, reply) = (
        "msg_198acc1db0013V4MEKRcfmYvtt:chatcmpl-tool-b5f7774ecdb70d58",
        "msg_198accaf2001JTZdDPBbxetEk2:text:0",
        "msg_198accd89001hG3ffj4MheRnb9:text:0",
    );
    let subagent = |status, summary: Option<&str>| {
        ThreadItem::new(
            spawn,
            ItemContent::Subagent {
                agent_type: "general".into(),
                description: "Reply with KIWI".into(),
                status,
                summary: summary.map(Into::into),
                model: Some("opencode/deepseek-v4.1-flash-free".into()),
                effort: None,
                in_run: None,
            },
        )
    };
    let text = |id: &str, parent: Option<&str>, text: &str| ThreadItem {
        id: id.into(),
        parent_item_id: parent.map(Into::into),
        content: ItemContent::AssistantMessage {
            text: text.into(),
            summarized: false,
        },
    };
    let provider = first_turn(&state, cx, &providers, "parent", 0);
    provider.play([
        ev::started(subagent(ItemStatus::InProgress, None)),
        ev::started(text(child, Some(spawn), "")),
        ev::delta(child, agent::DeltaKind::AssistantText, "KIWI"),
        ev::completed(text(child, Some(spawn), "KIWI")),
        ev::completed(subagent(ItemStatus::Completed, Some("KIWI"))),
        ev::started(text(reply, None, "")),
        ev::delta(
            reply,
            agent::DeltaKind::AssistantText,
            "The subagent said: KIWI",
        ),
        ev::completed(text(reply, None, "The subagent said: KIWI")),
        completed_turn("turn"),
    ]);
    cx.run_until_seen(|v| has_record(v, "parent", is_turn_end));
    let mirror = cx.seen().mirror(spawn).unwrap().id.clone();
    let ids = |t: &Timeline| -> Vec<String> {
        t.entries
            .iter()
            .filter(|e| {
                matches!(
                    e.content,
                    EntryContent::Item(
                        ItemContent::AssistantMessage { .. } | ItemContent::Subagent { .. }
                    )
                )
            })
            .map(|e| e.id.clone())
            .collect()
    };
    assert_eq!(ids(&cx.seen().timeline("parent")), [spawn, reply]);
    state.open(cx, &mirror);
    assert_eq!(ids(&cx.seen().timeline(&mirror)), [child]);
    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &test_store);
    state.open(cx, "parent");
    assert_eq!(ids(&cx.seen().timeline("parent")), [spawn, reply]);
}

#[test]
fn native_mirror_keeps_one_turn_across_residency_late_items_and_parent_completion() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-native-mirror-turn-lifecycle");
    stored_thread(
        &test_store,
        "lead",
        ProviderKind::Codex,
        &test_store.root().join("lead"),
        |_| {},
    );
    let mut cases = Vec::new();
    for evict in [false, true] {
        for late in [false, true] {
            for end in [
                MirrorEnd::SubagentCompleted,
                MirrorEnd::ParentTurnThenSubagentCompleted,
                MirrorEnd::SessionClosed,
                MirrorEnd::ForceTerminate,
                MirrorEnd::CancelViewed,
                MirrorEnd::CancelParked,
            ] {
                if late && end.ends_process() {
                    continue;
                }
                let parent = native_mirror_parent(evict, late, end);
                stored_thread(
                    &test_store,
                    &parent,
                    ProviderKind::Codex,
                    &test_store.root().join(&parent),
                    |m| {
                        if matches!(end, MirrorEnd::CancelViewed | MirrorEnd::CancelParked) {
                            m.parent_session_id = Some("lead".into());
                        }
                    },
                );
                cases.push((evict, late, end));
            }
        }
    }
    for filler in NATIVE_MIRROR_FILLERS {
        stored_thread(
            &test_store,
            filler,
            ProviderKind::Codex,
            &test_store.root().join(filler),
            |_| {},
        );
        test_store
            .append_event(filler, 1, &ev::user(&format!("{filler}-message"), "Hello"))
            .unwrap();
    }
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    for (launch, (evict, late, end)) in cases.into_iter().enumerate() {
        assert_native_mirror_turn_lifecycle(cx, &state, &providers, launch, evict, late, end);
    }
}

#[test]
fn nested_subagent_items_open_a_titled_mirror_under_the_child_mirror_and_close_it() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-nested-native-mirror");
    stored_thread(
        &test_store,
        "parent",
        ProviderKind::ClaudeCode,
        &test_store.root().join("parent"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let provider = first_turn(&state, cx, &providers, "parent", 0);
    provider.play([
        ev::started(subagent_item(
            "toolu_child",
            None,
            "general-purpose",
            "Research hosting",
            ItemStatus::InProgress,
        )),
        ev::started(subagent_item(
            "toolu_grandchild",
            Some("toolu_child"),
            "Explore",
            "Research Workers limits\nwith sources",
            ItemStatus::InProgress,
        )),
    ]);
    cx.run_until_seen(|v| v.mirror("toolu_grandchild").is_some());
    let child_id = cx.seen().mirror("toolu_child").unwrap().id.clone();
    let grandchild = cx
        .seen()
        .mirror("toolu_grandchild")
        .cloned()
        .expect("grandchild mirror");
    assert_eq!(
        grandchild.parent_session_id.as_deref(),
        Some(child_id.as_str())
    );
    assert_eq!(grandchild.title, "Explore: Research Workers limits");
    state.open(cx, &child_id);
    assert!(
        cx.seen()
            .timeline(&child_id)
            .entries
            .iter()
            .any(|e| e.id == "toolu_grandchild"
                && matches!(e.content, EntryContent::Item(ItemContent::Subagent { .. })))
    );

    provider.play([AgentEvent::ItemBackgrounded {
        item_id: "toolu_grandchild".into(),
        parent_item_id: Some("toolu_child".into()),
    }]);
    cx.run_until_seen(|v| {
        has_record(v, &child_id, |e| {
            matches!(e, AgentEvent::ItemBackgrounded { .. })
        })
    });
    assert!(matches!(
        cx.seen().status(&child_id).background_tasks.as_slice(),
        [listed] if listed.task.item_id.as_deref() == Some("toolu_grandchild") && listed.task.kind == agent::BackgroundKind::Agent
    ));
    assert!(cx.seen().status("parent").background_tasks.is_empty());

    state.open(cx, &grandchild.id);
    provider.play([ev::completed(item::with_parent(
        item::user("toolu_grandchild:user-1", "Fetch the limits page."),
        "toolu_grandchild",
    ))]);
    cx.run_until_seen(|v| {
        v.timeline(&grandchild.id)
            .entries
            .iter()
            .any(|e| e.id == "toolu_grandchild:user-1")
    });
    assert_eq!(
        cx.seen()
            .sessions()
            .filter(|m| m.native_subagent.as_deref() == Some("toolu_grandchild"))
            .count(),
        1
    );
    assert_eq!(
        cx.seen()
            .sessions()
            .filter(|m| m.parent_session_id.as_deref() == Some("parent"))
            .count(),
        1
    );

    provider.play([
        ev::updated(subagent_item(
            "toolu_grandchild",
            Some("toolu_child"),
            "Explore",
            "Research Workers limits",
            ItemStatus::Completed,
        )),
        ev::completed(subagent_item(
            "toolu_child",
            None,
            "general-purpose",
            "Research hosting",
            ItemStatus::Completed,
        )),
    ]);
    cx.run_until_seen(|v| {
        has_record(
            v,
            "parent",
            |e| matches!(e, AgentEvent::ItemCompleted(i) if i.id == "toolu_child"),
        )
    });
    let parent_items: Vec<_> = cx
        .seen()
        .timeline("parent")
        .entries
        .iter()
        .filter(|e| matches!(e.content, EntryContent::Item(ref i) if !matches!(i, ItemContent::UserMessage { .. })))
        .map(|e| e.id.clone())
        .collect();
    assert_eq!(parent_items, ["toolu_child"]);

    provider.play([
        ev::started(subagent_item(
            "toolu_grandchild_2",
            Some("toolu_child"),
            "Explore",
            "Check pricing",
            ItemStatus::InProgress,
        )),
        ev::completed(item::with_parent(
            item::assistant("toolu_grandchild_2:msg:0", "Fetching pricing."),
            "toolu_grandchild_2",
        )),
        ev::completed(item::with_parent(
            item::assistant("toolu_orphan:msg:0", "working"),
            "toolu_orphan",
        )),
        AgentEvent::SessionClosed { reason: None },
    ]);
    cx.run_until_seen(|v| {
        has_record(v, "parent", |e| {
            matches!(e, AgentEvent::SessionClosed { .. })
        })
    });
    assert_eq!(
        item_status(cx.seen(), &child_id, "toolu_grandchild_2"),
        Some(ItemStatus::Interrupted)
    );
    let second = cx
        .seen()
        .mirror("toolu_grandchild_2")
        .cloned()
        .expect("second grandchild mirror");
    assert_eq!(second.parent_session_id.as_deref(), Some(child_id.as_str()));
    let orphan = cx
        .seen()
        .mirror("toolu_orphan")
        .cloned()
        .expect("unknown-parent mirror");
    assert_eq!(orphan.title, "subagent");
    state.open(cx, &second.id);
    state.open(cx, &orphan.id);
    let records = cx.seen().records(&grandchild.id);
    assert!(
        matches!(&records.first().unwrap().event, AgentEvent::TurnStarted { turn_id } if turn_id == "toolu_grandchild")
    );
    assert!(matches!(
        &records.last().unwrap().event,
        AgentEvent::TurnCompleted {
            status: TurnStatus::Completed,
            ..
        }
    ));
    assert!(
        matches!(&cx.seen().records(&second.id).last().unwrap().event, AgentEvent::TurnCompleted { turn_id, status: TurnStatus::Interrupted, .. } if turn_id == "toolu_grandchild_2")
    );
    assert!(
        matches!(&cx.seen().records(&orphan.id).last().unwrap().event, AgentEvent::TurnCompleted { turn_id, status: TurnStatus::Interrupted, .. } if turn_id == "toolu_orphan")
    );
    assert!(cx.seen().records(&child_id).iter().all(|s| match &s.event {
        AgentEvent::ItemStarted(i) | AgentEvent::ItemUpdated(i) | AgentEvent::ItemCompleted(i) =>
            i.parent_item_id.is_none(),
        _ => true,
    }));
}

#[test]
fn running_native_subagent_holds_idle_reap_until_done() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-native-subagent-idle-reap");
    stored_thread(
        &test_store,
        "parent",
        ProviderKind::Antigravity,
        &test_store.root().join("parent"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    let provider = first_turn(&state, cx, &providers, "parent", 0);
    provider.play([
        ev::started(subagent_item(
            "call_sub",
            None,
            "worker",
            "Long running worker",
            ItemStatus::InProgress,
        )),
        completed_turn("turn-0"),
    ]);
    cx.run_until_seen(|v| v.mirror("call_sub").is_some() && has_record(v, "parent", is_turn_end));

    cx.clock
        .advance(RESIDENT_IDLE_GRACE + Duration::from_secs(60));
    provider.fence(cx, "parent");
    assert!(
        next_command(&provider.commands).is_err(),
        "parent stays alive while native subagent runs"
    );

    provider.play([ev::completed(subagent_item(
        "call_sub",
        None,
        "worker",
        "Long running worker",
        ItemStatus::Completed,
    ))]);
    cx.run_until_seen(|v| has_record(v, &v.mirror("call_sub").unwrap().id, is_turn_end));
    cx.clock
        .advance(RESIDENT_IDLE_GRACE + Duration::from_secs(60));
    assert!(matches!(
        provider.next_command(cx),
        SessionCommand::Shutdown
    ));
}

#[test]
fn session_status_lists_all_native_subagents_from_full_history() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-native-subagent-status-list");
    stored_thread(
        &test_store,
        "parent",
        ProviderKind::ClaudeCode,
        &test_store.root().join("parent"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    state.subscribe(
        cx,
        Topic::SessionStatus {
            session_id: "parent".into(),
        },
    );
    let provider = first_turn(&state, cx, &providers, "parent", 0);

    provider.play([
        ev::started(subagent_item(
            "call_early",
            None,
            "Explore",
            "Long background scan",
            ItemStatus::InProgress,
        )),
        AgentEvent::ItemBackgrounded {
            item_id: "call_early".into(),
            parent_item_id: None,
        },
        ev::completed(ThreadItem::new(
            "call_recent",
            ItemContent::Subagent {
                agent_type: "general".into(),
                description: "Quick check".into(),
                status: ItemStatus::Completed,
                summary: Some("Line 1\n\n  Line 2".into()),
                model: Some("claude-sonnet".into()),
                effort: Some("high".into()),
                in_run: None,
            },
        )),
        completed_turn("turn-0"),
    ]);
    cx.run_until_seen(|v| v.has_status("parent") && v.status("parent").native_subagents.len() == 2);

    let subs = &cx.seen().status("parent").native_subagents;
    assert_eq!(
        (subs[0].item_id.as_str(), subs[0].status, subs[0].background),
        ("call_early", ItemStatus::InProgress, true)
    );
    assert_eq!(
        (subs[1].item_id.as_str(), subs[1].status, subs[1].background),
        ("call_recent", ItemStatus::Completed, false)
    );
    assert_eq!(subs[1].preview.as_deref(), Some("Line 1 Line 2"));
    assert_eq!(subs[1].model.as_deref(), Some("claude-sonnet"));
    assert_eq!(subs[1].effort.as_deref(), Some("high"));
}

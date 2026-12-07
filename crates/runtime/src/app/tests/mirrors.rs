use super::*;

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
fn a_native_subagents_activity_is_published_on_its_mirror() {
    use tcode_core::session::LatestActivity;
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-mirror-activity");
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
    provider.play([ev::started(item::subagent(
        "spawn",
        None,
        "explorer",
        "Audit",
        ItemStatus::InProgress,
    ))]);
    cx.run_until_seen(|v| v.mirror("spawn").is_some());
    let mirror = cx.seen().mirror("spawn").unwrap().id.clone();
    provider.play([ev::started(item::with_parent(
        item::cmd("child", "ls", ItemStatus::InProgress),
        "spawn",
    ))]);
    let ls = Some(LatestActivity::Command { text: "ls".into() });
    cx.run_until_seen(|v| v.activity(&mirror).unwrap().latest_activity == ls);
    assert_eq!(
        cx.seen().activity("lead").unwrap().latest_activity,
        Some(LatestActivity::Subagent {
            description: "Audit".into()
        })
    );

    provider.play([ev::completed(item::subagent(
        "spawn",
        None,
        "explorer",
        "Audit",
        ItemStatus::Completed,
    ))]);
    cx.run_until_seen(|v| {
        has_record(
            v,
            "lead",
            |e| matches!(e, AgentEvent::ItemCompleted(i) if i.id == "spawn"),
        )
    });
    assert_eq!(cx.seen().activity(&mirror).unwrap().latest_activity, None);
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
        AgentEvent::ApprovalRequested(agent::ApprovalRequest {
            id: "approval".into(),
            turn_id: None,
            parent_item_id: Some("nested".into()),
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
        }),
        AgentEvent::UserInputRequested {
            request_id: "question".into(),
            parent_item_id: Some("spawn".into()),
            questions: Vec::new(),
            delivery: agent::UserInputDelivery::Blocking,
        },
    ]);
    let asking = |cx: &TestAppContext| cx.seen().activity("lead").unwrap().asking.clone();
    cx.run_until_seen(|v| v.activity("lead").unwrap().asking.len() == 2);
    assert_eq!(
        asking(cx),
        [
            SubagentAsking {
                item_id: "nested".into(),
                agent_type: "general-purpose".into(),
                description: "Read the router".into(),
                kind: AskingKind::Approval
            },
            SubagentAsking {
                item_id: "spawn".into(),
                agent_type: "Explore".into(),
                description: "Audit the routing".into(),
                kind: AskingKind::Question
            },
        ]
    );

    state.cmd_ok(
        cx,
        Command::RespondApproval {
            session_id: "lead".into(),
            request_id: "approval".into(),
            decision: ApprovalDecision::Option("allow".into()),
        },
    );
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
fn a_turn_left_open_in_the_log_reports_no_activity() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-stale-activity");
    stored_thread(
        &test_store,
        "stale",
        ProviderKind::Codex,
        &test_store.root().join("stale"),
        |_| {},
    );
    for (ts, event) in [
        ev::turn_started("turn"),
        ev::started(item::reasoning("thought", "")),
    ]
    .iter()
    .enumerate()
    {
        test_store.append_event("stale", ts as u64, event).unwrap();
    }
    let (state, _providers) = played_host(cx, &test_store);
    state.subscribe(cx, Topic::Index);
    state.open(cx, "stale");
    assert_eq!(cx.seen().activity("stale").unwrap().latest_activity, None);
}

#[test]
fn provider_native_subagent_events_create_and_feed_read_only_mirror_session() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-native-subagent-mirror-test");
    stored_thread(
        &test_store,
        "parent",
        ProviderKind::Codex,
        &test_store.root().join("parent"),
        |m| {
            m.model = Some("gpt-test".into());
            m.option_selections = vec![OptionSelection {
                id: "reasoningEffort".into(),
                value: serde_json::json!("high"),
            }];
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
    let mut cases = Vec::new();
    for evict in [false, true] {
        for late in [false, true] {
            for end in [
                MirrorEnd::SubagentCompleted,
                MirrorEnd::ParentTurnThenSubagentCompleted,
                MirrorEnd::SessionClosed,
            ] {
                if late && end == MirrorEnd::SessionClosed {
                    continue;
                }
                let parent = native_mirror_parent(evict, late, end);
                stored_thread(
                    &test_store,
                    &parent,
                    ProviderKind::Codex,
                    &test_store.root().join(&parent),
                    |_| {},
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
        AgentEvent::SessionClosed { reason: None },
    ]);
    cx.run_until_seen(|v| {
        has_record(v, "parent", |e| {
            matches!(e, AgentEvent::SessionClosed { .. })
        })
    });
    let second = cx
        .seen()
        .mirror("toolu_grandchild_2")
        .cloned()
        .expect("second grandchild mirror");
    assert_eq!(second.parent_session_id.as_deref(), Some(child_id.as_str()));
    state.open(cx, &second.id);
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
    assert!(cx.seen().records(&child_id).iter().all(|s| match &s.event {
        AgentEvent::ItemStarted(i) | AgentEvent::ItemUpdated(i) | AgentEvent::ItemCompleted(i) =>
            i.parent_item_id.is_none(),
        _ => true,
    }));
}

#[test]
fn unknown_parent_mirror_closes_when_the_parent_session_closes() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-unknown-parent-native-mirror");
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
    provider.play([ev::completed(item::with_parent(
        item::assistant("toolu_orphan:msg:0", "working"),
        "toolu_orphan",
    ))]);
    cx.run_until_seen(|v| v.mirror("toolu_orphan").is_some());
    let mirror = cx.seen().mirror("toolu_orphan").unwrap().clone();
    assert_eq!(mirror.title, "subagent");
    provider.play([AgentEvent::SessionClosed { reason: None }]);
    cx.run_until_seen(|v| {
        has_record(v, "parent", |e| {
            matches!(e, AgentEvent::SessionClosed { .. })
        })
    });
    state.open(cx, &mirror.id);
    assert!(
        matches!(&cx.seen().records(&mirror.id).last().unwrap().event, AgentEvent::TurnCompleted { turn_id, status: TurnStatus::Interrupted, .. } if turn_id == "toolu_orphan")
    );
}

#[test]
fn loading_a_mirror_with_an_open_turn_and_no_live_parent_ends_it() {
    let cx = &mut TestAppContext::default();
    let test_store = TestStore::new("tcode-orphaned-native-mirror-repair");
    stored_thread(
        &test_store,
        "parent",
        ProviderKind::ClaudeCode,
        Path::new("/tmp"),
        |_| {},
    );
    stored_thread(
        &test_store,
        "mirror",
        ProviderKind::ClaudeCode,
        Path::new("/tmp"),
        |m| {
            m.title = "subagent".into();
            m.parent_session_id = Some("parent".into());
            m.native_subagent = Some("toolu_zombie".into());
        },
    );
    for (i, event) in [
        ev::turn_started("toolu_zombie"),
        ev::assistant("toolu_zombie:msg:0", "Research complete."),
    ]
    .iter()
    .enumerate()
    {
        test_store
            .append_event("mirror", 1_000 + i as u64, event)
            .unwrap();
    }
    let (state, _providers) = played_host(cx, &test_store);
    state.open(cx, "mirror");
    cx.run_until_seen(|v| has_record(v, "mirror", is_turn_end));
    let records = cx.seen().records("mirror");
    assert_eq!(records.len(), 3);
    assert!(
        matches!(&records[2].event, AgentEvent::TurnCompleted { turn_id, status: TurnStatus::Interrupted, .. } if turn_id == "toolu_zombie")
    );
    let timeline = cx.seen().timeline("mirror");
    assert!(!timeline.turn_running && timeline.turns[0].status == Some(TurnStatus::Interrupted));
    assert!(!cx.seen().status("mirror").activity.turn_running);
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

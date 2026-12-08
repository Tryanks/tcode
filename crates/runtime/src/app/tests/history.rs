use super::*;

fn warn(message: &str) -> AgentEvent {
    AgentEvent::Warning {
        message: message.into(),
    }
}

fn sub_session(id: &str, after: Option<u64>) -> Subscription {
    Subscription {
        known_index: None,
        topic: Topic::SessionEvents {
            session_id: id.into(),
        },
        after,
    }
}

fn raw_msg(
    state: &TestEntity,
    cx: &mut TestAppContext,
    id: u64,
    payload: tcode_protocol::ClientPayload,
    policy: tcode_client::attachment::AttachmentPolicy,
) {
    state.update(cx, |s, host_cx| {
        crate::pipe::handle_client_message(
            s,
            host_cx,
            tcode_protocol::ClientMessage {
                principal: None,
                key: None,
                id,
                payload,
            },
            policy,
        );
    });
}

fn page_q(session_id: &str, before: u64, limit: u32) -> tcode_protocol::Query {
    tcode_protocol::Query::SessionHistoryPage {
        session_id: session_id.into(),
        before,
        limit,
    }
}

fn read_item_q(session_id: &str, item_id: &str) -> tcode_protocol::Query {
    tcode_protocol::Query::ReadItemOutput {
        session_id: session_id.into(),
        item_id: item_id.into(),
    }
}

fn sub_payload(id: &str, after: Option<u64>) -> tcode_protocol::ClientPayload {
    tcode_protocol::ClientPayload::Subscribe(sub_session(id, after))
}

type Window = (u64, u64, Vec<StoredEvent>, u64, u64, bool);

fn window_of(event: &ServerEvent) -> Option<Window> {
    match event {
        ServerEvent::SessionSnapshot {
            from,
            end,
            records,
            total,
            total_turns,
            truncated,
        } => Some((
            *from,
            *end,
            records.clone(),
            *total,
            *total_turns,
            *truncated,
        )),
        _ => None,
    }
}

fn collect_until_ack(
    state: &TestEntity,
    cx: &mut TestAppContext,
    id: u64,
    payload: tcode_protocol::ClientPayload,
) -> Vec<HostMessage> {
    state.deliver(cx, id, payload);
    cx.run_until_sent(|m| matches!(m, HostMessage::Ack { id: a, .. } if *a == id).then_some(()))
        .1
}

fn window_reply(
    state: &TestEntity,
    cx: &mut TestAppContext,
    id: u64,
    session: &str,
    after: Option<u64>,
) -> Window {
    collect_until_ack(state, cx, id, sub_payload(session, after))
        .iter()
        .find_map(|m| match m {
            HostMessage::Event(EventEnvelope {
                request_id: Some(req),
                event,
                ..
            }) if *req == id => window_of(event),
            _ => None,
        })
        .expect("a window answers the subscription")
}

#[test]
fn mux_clients_target_independent_drafts_and_receive_only_their_session_tail() {
    use crate::pipe::{HostServices, spawn_host};
    use tcode_client::HostLink;
    use tcode_protocol::Topic;

    let root = TestStore::new("p4a-two-clients");
    let first = scripted_provider(ProviderKind::ClaudeCode);
    let second = scripted_provider(ProviderKind::ClaudeCode);
    let (fc, sc) = (first.commands.clone(), second.commands.clone());
    let provider_events = [first.events.clone(), second.events.clone()];
    let launcher = ProviderLauncher(Arc::new(move |kind, options| {
        let l = if options.cwd.ends_with("one") {
            &first
        } else {
            &second
        }
        .launcher
        .clone();
        Box::pin(async move { (l.0)(kind, options).await })
    }));
    let host = spawn_host(
        (*root).clone(),
        HostServices {
            provider_launcher: launcher,
            ..HostServices::default()
        },
    )
    .unwrap();
    let mux = tcode_traverse::HostMux::new(host.attachments.clone(), host.from_host.clone());
    let (one, two) = (connect_mux_link(&mux), connect_mux_link(&mux));
    let draft = |link: &HostLink, name: &str| {
        let cwd = root.root().join(name);
        std::fs::create_dir_all(&cwd).unwrap();
        let CommandResponse::SessionId(Some(id)) = link
            .command_blocking(Command::StartDraft {
                project_id: "shared-project".into(),
                cwd,
            })
            .unwrap()
        else {
            panic!("draft id missing");
        };
        link.subscribe(sub_session(&id, None)).unwrap();
        let win = link
            .events()
            .recv_blocking()
            .expect("subscription answered");
        assert!(matches!(win.event, ServerEvent::SessionSnapshot { .. }));
        id
    };
    let (id_one, id_two) = (draft(&one, "one"), draft(&two, "two"));
    assert_ne!(id_one, id_two);
    for (link, id, text) in [
        (&one, &id_one, "from desktop"),
        (&two, &id_two, "from phone"),
    ] {
        let cmd = Command::SendTurn {
            session_id: id.into(),
            text: text.into(),
            attachment_paths: Vec::new(),
        };
        link.command_blocking(cmd).unwrap();
    }
    for (cmds, exp) in [(&fc, "from desktop"), (&sc, "from phone")] {
        let SessionCommand::SendTurn { text, .. } = cmds.recv_blocking().unwrap() else {
            panic!("expected send");
        };
        assert_eq!(text, exp);
    }
    for events in &provider_events {
        for text in ["first", "second", "third"] {
            events.try_send(warn(text)).unwrap();
        }
    }
    let mut received = [Vec::new(), Vec::new()];
    for (link, rx) in [&one, &two].into_iter().zip(&mut received) {
        let events = link.events();
        while rx
            .iter()
            .filter(|e: &&EventEnvelope| matches!(e.event, ServerEvent::SessionEvent(_)))
            .count()
            < 3
        {
            rx.push(events.recv_blocking().unwrap());
        }
    }
    for ((link, id), mut rx) in [(&one, &id_one), (&two, &id_two)].into_iter().zip(received) {
        let events = link.events();
        smol::block_on(smol::future::race(
            async {
                link.command(Command::ClearRelaunchMarker).await.unwrap();
            },
            async {
                loop {
                    rx.push(events.recv().await.unwrap());
                }
            },
        ));
        while let Ok(event) = events.try_recv() {
            rx.push(event);
        }
        let mut records = 0;
        for event in rx {
            assert_eq!(
                event.topic,
                Topic::SessionEvents {
                    session_id: id.clone()
                }
            );
            records += usize::from(matches!(event.event, ServerEvent::SessionEvent(_)));
        }
        assert_eq!(records, 3);
        link.subscribe(sub_session(id, Some(1))).unwrap();
        link.command_blocking(Command::ClearRelaunchMarker).unwrap();
        let ServerEvent::SessionSnapshot { from, records, .. } = events.try_recv().unwrap().event
        else {
            panic!("expected tail");
        };
        assert_eq!((from, records.len()), (1, 2));
        assert!(
            matches!(&records[0].event, AgentEvent::Warning { message } if message == "second")
        );
        assert!(events.try_recv().is_err());
        link.subscribe(sub_session(id, Some(99))).unwrap();
        link.command_blocking(Command::ClearRelaunchMarker).unwrap();
        assert!(matches!(
            events.try_recv().unwrap().event,
            ServerEvent::SessionSnapshot { from: 0, records, .. } if records.len() == 3
        ));
    }
    assert!(
        one.events().try_recv().is_err(),
        "second client's subscription leaked"
    );
    one.shutdown_blocking().unwrap();
    host.to_host.close();
    host.stopped.recv_blocking().unwrap();
}

#[test]
fn archived_revision_invalidates_sharing_facts_when_another_thread_or_draft_leaves() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("archived-worktree-sharing");
    let project = Project::from_root(store.root().join("project"));
    store.upsert_project(&project).unwrap();
    let mut owner = SessionMeta::new(ProviderKind::Codex, store.root().join("owner"), None);
    owner.id = "owner".into();
    owner.archived_at = Some(1);
    owner.worktree = Some(WorktreeInfo {
        root_project_path: project.root.clone(),
        base: "main".into(),
        branch: "tcode/owner".into(),
    });
    store.upsert_meta(&owner).unwrap();
    let mut fork = SessionMeta::new(ProviderKind::Codex, owner.cwd.join("nested"), None);
    fork.id = "fork".into();
    store.upsert_meta(&fork).unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.update(cx, |state, cx| {
        let before = state.archived_sessions();
        assert!(before.worktree_shared.contains("owner"));
        state.delete_session("fork", false, cx).detach();
        let after = state.archived_sessions();
        assert!(after.revision > before.revision && !after.worktree_shared.contains("owner"));
        let draft = state
            .host
            .start_draft(project.id.clone(), owner.cwd.clone(), cx)
            .unwrap();
        let shared = state.archived_sessions();
        assert!(shared.revision > after.revision && shared.worktree_shared.contains("owner"));
        state.shutdown_active(&draft, cx);
        let unshared = state.archived_sessions();
        assert!(unshared.revision > shared.revision && !unshared.worktree_shared.contains("owner"));
    });
}

#[test]
fn usage_projection_survives_a_partial_history_window() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("session-plan-usage-window");
    let id = "plan-usage";
    stored_thread(
        &store,
        id,
        ProviderKind::ClaudeCode,
        &store.root().join("thread"),
        |meta| {
            meta.model = Some("claude-sonnet-4-6".into());
            meta.option_selections = vec![ev::select("contextWindow", 500_000)];
        },
    );
    let (state, providers) = played_host(cx, &store);
    let provider = first_turn(&state, cx, &providers, id, 0);
    provider.play([
        AgentEvent::TokenUsage(agent::TokenUsage {
            context_window: Some(1_000_000),
            used_tokens: Some(1234),
            total_processed_tokens: Some(9876),
            freshness: agent::ContextFreshness::Current,
            ..Default::default()
        }),
        completed_turn("turn"),
    ]);
    state.send(cx, id, "again");
    provider.start_turn(cx, "second");
    provider.play((0..401).map(|i| warn(&format!("later record {i}"))));
    provider.fence(cx, id);
    state.leave(cx, id);
    state.open(cx, id);
    assert!(
        !cx.seen()
            .records(id)
            .iter()
            .any(|r| matches!(r.event, AgentEvent::TokenUsage(_)))
    );
    assert!(cx.seen().timeline(id).usage.is_none());
    let status = cx.seen().status(id);
    let usage = status.usage.unwrap();
    assert_eq!(usage.used_tokens, Some(1234));
    assert_eq!(usage.total_processed_tokens, Some(9876));
    assert_eq!(
        (usage.context_window, status.context_window),
        (Some(1_000_000), Some(500_000))
    );
}

#[test]
fn interrupt_reports_stopping_until_the_turn_completes() {
    let cx = &mut TestAppContext::default();
    let (_store, state, _providers, provider) =
        played_thread(cx, "interrupt-stopping", "thread", ProviderKind::ClaudeCode);
    assert!(!cx.seen().status("thread").stopping);
    state
        .command(
            cx,
            Command::Interrupt {
                session_id: "thread".into(),
            },
        )
        .unwrap();
    assert!(cx.seen().status("thread").stopping);
    assert!(matches!(
        provider.next_command(cx),
        SessionCommand::Interrupt
    ));
    provider.play([turn_completed("turn", TurnStatus::Interrupted)]);
    cx.run_until_seen(|view| has_record(view, "thread", is_turn_end));
    let status = cx.seen().status("thread");
    assert!(!status.stopping && !status.activity.turn_running);
}

#[test]
fn status_carries_the_running_turn_while_in_flight_and_open_requests_while_live() {
    let cx = &mut TestAppContext::default();
    let (_store, state, _providers, provider) = played_thread(
        cx,
        "status-running-turn",
        "thread",
        ProviderKind::ClaudeCode,
    );
    provider.play([completed_turn("turn")]);
    state.send(cx, "thread", "again");
    provider.start_turn(cx, "turn-2");
    provider.play([AgentEvent::UserInputRequested {
        request_id: "ask".into(),
        parent_item_id: None,
        questions: Vec::new(),
        delivery: agent::UserInputDelivery::Blocking,
    }]);
    provider.fence(cx, "thread");
    let started_at = cx.seen().timeline("thread").turns[1].start_ts;
    assert!(started_at.is_some());
    let status = cx.seen().status("thread");
    assert_eq!(
        status.running_turn,
        Some(tcode_core::session::RunningTurn {
            turn: 1,
            started_at
        })
    );
    assert_eq!(
        status
            .pending_user_input
            .as_ref()
            .map(|p| p.request_id.as_str()),
        Some("ask")
    );
    let approval = |id: &str| {
        AgentEvent::ApprovalRequested(agent::ApprovalRequest {
            id: id.into(),
            turn_id: None,
            parent_item_id: Some("toolu_agent".into()),
            kind: agent::ApprovalKind::ExecCommand {
                command: "cp a b".into(),
                cwd: None,
                description: None,
            },
            reason: None,
            blocked_path: None,
            options: Vec::new(),
        })
    };
    provider.play([
        approval("subagent-during-turn"),
        completed_turn("turn-2"),
        approval("subagent-between-turns"),
    ]);
    provider.fence(cx, "thread");
    let status = cx.seen().status("thread");
    assert_eq!(status.running_turn, None);
    let ids: Vec<_> = status
        .pending_approvals
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ids, ["subagent-during-turn", "subagent-between-turns"]);
    assert!(status.activity.waiting_for_approval);
}

#[test]
fn a_cursor_is_answered_in_one_reply_that_reaches_the_end_of_the_log() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("history-cursor-reply");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let long = |index: usize| format!("{index}{}", "x".repeat(200 * 1024));
    let messages: Vec<String> = ["first".to_owned()]
        .into_iter()
        .chain((0..3).map(long))
        .chain(["last".to_owned()])
        .collect();
    let records = messages.iter().enumerate().map(|(ts, model)| {
        stored(
            ts as u64,
            AgentEvent::SessionModel {
                model: model.clone(),
            },
        )
    });
    state.update(cx, |s, _| {
        s.event_records.insert("away".into(), session_log(records));
    });
    let reply = |messages: &[HostMessage], id: u64| -> serde_json::Value {
        let ev = messages
            .iter()
            .find(|m| matches!(m, HostMessage::Event(EventEnvelope { request_id: Some(r), .. }) if *r == id))
            .expect("a snapshot answers the subscription");
        serde_json::from_str(&tcode_protocol::encode_line(ev).unwrap()).unwrap()
    };
    let rec = |ts: usize| serde_json::json!({"ts": ts, "event": {"type": "session_model", "model": messages[ts]}});
    let behind = reply(
        &collect_until_ack(&state, cx, 1, sub_payload("away", Some(1))),
        1,
    );
    assert_eq!(
        behind,
        serde_json::json!({"type": "event", "content": {
            "request_id": 1,
            "topic": {"type": "session_events", "content": {"session_id": "away"}},
            "event": {"type": "session_snapshot", "content": {
                "from": 2, "end": 5, "records": [rec(2), rec(3), rec(4)], "total": 5, "total_turns": 0, "truncated": true,
            }},
        }}),
    );
    let near = reply(
        &collect_until_ack(&state, cx, 2, sub_payload("away", Some(3))),
        2,
    );
    assert_eq!(
        near,
        serde_json::json!({"type": "event", "content": {
            "request_id": 2,
            "topic": {"type": "session_events", "content": {"session_id": "away"}},
            "event": {"type": "session_snapshot", "content": {
                "from": 3, "end": 5, "records": [rec(3), rec(4)], "total": 5, "total_turns": 0, "truncated": false,
            }},
        }}),
    );
}

#[test]
fn session_history_snapshot_pages_and_absolute_tail_cursors() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("history-pages");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.update(cx, |state, _| {
        let records: Vec<StoredEvent> = (0..2000)
            .map(|i| {
                stored(
                    i,
                    AgentEvent::SessionModel {
                        model: format!("event {i}"),
                    },
                )
            })
            .collect();
        state
            .event_records
            .insert("large".into(), session_log(records.clone()));
        let sub = sub_session("large", None);
        let (from, tail, total, truncated) = extract!(
            events_reply(state, &sub).event,
            ServerEvent::SessionSnapshot { from, records: tail, total, truncated, .. } => (from, tail, total, truncated)
        );
        assert_eq!((from, total, truncated), (1600, 2000, false));
        assert_eq!(tail, records[1600..]);
        let (mut before, mut loaded) = (from, tail);
        while before > 0 {
            let (page, from, end, truncated) = extract!(
                state.event_records["large"].history_page(before, 200, None),
                QueryResponse::SessionHistoryPage { records: page, from, end, truncated } => (page, from, end, truncated)
            );
            assert!(!truncated);
            assert_eq!((end, from + page.len() as u64), (before, before));
            loaded.splice(0..0, page);
            before = from;
        }
        assert_eq!(loaded, records);
        for after in [0, 17, 1800, 1999, 2000] {
            let (from, tail) = extract!(
                events_reply(state, &sub_session("large", Some(after))).event,
                ServerEvent::SessionSnapshot { from, records: tail, .. } => (from, tail)
            );
            assert_eq!(from, after);
            assert_eq!(tail, records[after as usize..]);
        }
    });
}

#[test]
fn history_snapshot_and_pages_start_at_turn_boundaries() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("history-turn-pages");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.update(cx, |state, _| {
        let (mut records, mut turn_starts) = (Vec::new(), Vec::new());
        for (ts, event) in streamed_turn_events(5) {
            if matches!(event, AgentEvent::ItemCompleted(_)) {
                turn_starts.push(records.len());
            }
            records.push(stored(ts, event));
        }
        assert_eq!(turn_starts, [0, 303, 606, 909, 1212]);
        state
            .event_records
            .insert("streamed".into(), session_log(records.clone()));
        let from = extract!(
            events_reply(state, &sub_session("streamed", None)).event,
            ServerEvent::SessionSnapshot { from, .. } => from
        );
        assert_eq!(from, 909, "400th-from-last falls in turn 3, loaded whole");
        let (page_from, end, page, truncated) = extract!(
            state.event_records["streamed"].history_page(from, 200, None),
            QueryResponse::SessionHistoryPage { from: page_from, end, records: page, truncated } => (page_from, end, page, truncated)
        );
        assert_eq!((page_from, end), (606, 909));
        let text = extract!(&page[2].event, AgentEvent::Delta { text, .. } => text);
        assert_eq!(
            (page.len(), text.as_str()),
            (4, "word ".repeat(300).as_str())
        );
        assert_eq!(
            (&page[..2], &page[3], truncated),
            (&records[606..608], &records[908], false)
        );
    });
}

#[test]
fn an_appended_record_reaches_the_window_and_the_pages_after_it() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("history-log-residency");
    open_stored_session(&store, "resident");
    let persisted = persist_streamed_turns(&store, "resident", 2).len() as u64;
    let (state, providers) = played_host(cx, &store);
    window_reply(&state, cx, 1, "resident", None);
    state.send(cx, "resident", "one more question");
    let (delivery_id, _) = providers.started(cx, 0).next_turn(cx);
    providers
        .started(cx, 0)
        .play([AgentEvent::TurnAccepted { delivery_id }]);
    let asked = |e: &AgentEvent| matches!(e, AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::UserMessage { text, .. }, .. }) if text == "one more question");
    cx.run_until_seen(|view| has_record(view, "resident", asked));
    let win = window_reply(&state, cx, 2, "resident", Some(persisted));
    assert_eq!((win.3, win.4), (persisted + 1, 3));
    assert!(matches!(&win.2[..], [record] if asked(&record.event)));
    let (from, records) = extract!(
        state.query(cx, page_q("resident", persisted + 1, 1)),
        Ok(QueryResponse::SessionHistoryPage { from, records, .. }) => (from, records)
    );
    assert_eq!((from, records.len()), (persisted, 1));
}

#[test]
fn index_and_visit_changes_cross_the_wire_one_thread_at_a_time() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("index-deltas");
    let project = Project::from_root(store.root().join("project"));
    store.upsert_project(&project).unwrap();
    for id in ["kept", "archived"] {
        let mut meta = SessionMeta::new(ProviderKind::Codex, project.root.clone(), None);
        meta.id = id.into();
        meta.project_id = Some(project.id.clone());
        store.upsert_meta(&meta).unwrap();
    }
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.deliver(
        cx,
        1000,
        tcode_protocol::ClientPayload::Subscribe(Subscription::new(Topic::Index)),
    );
    cx.run_until_parked();
    cx.drain_outgoing();
    let topic_events = |cx: &mut TestAppContext, wanted: &Topic| -> Vec<ServerEvent> {
        cx.drain_outgoing()
            .into_iter()
            .filter_map(|m| match m {
                HostMessage::Event(EventEnvelope { topic, event, .. }) if &topic == wanted => {
                    Some(event)
                }
                _ => None,
            })
            .collect()
    };
    state.dispatch_command(
        cx,
        1,
        Command::ArchiveSession {
            session_id: "archived".into(),
        },
    );
    cx.run_until_parked();
    let events = topic_events(cx, &Topic::Index);
    assert!(events.iter().any(
        |e| matches!(e, ServerEvent::IndexRemoveSession { session_id } if session_id == "archived")
    ));
    assert!(events.iter().any(|e| matches!(
        e,
        ServerEvent::IndexSummaryReplaced(s) if s.archived_counts.get(&project.id) == Some(&1)
    )));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ServerEvent::IndexSnapshot(_)))
    );
    state.read(|state| {
        assert_eq!(
            state
                .index_snapshot()
                .sessions
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["kept"]
        );
        assert_eq!(
            state
                .archived_sessions()
                .sessions
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["archived"]
        );
    });

    let revision = state.read(|state| state.index_snapshot().summary.archived_revision);
    state.dispatch_command(
        cx,
        2,
        Command::RenameSession {
            session_id: "archived".into(),
            title: "Archived rename".into(),
        },
    );
    cx.run_until_parked();
    let summary_revision = cx
        .drain_outgoing()
        .into_iter()
        .find_map(|m| match m {
            HostMessage::Event(EventEnvelope {
                event: ServerEvent::IndexSummaryReplaced(s),
                ..
            }) => Some(s.archived_revision),
            _ => None,
        })
        .expect("archived rename must invalidate held list");
    assert!(summary_revision > revision);
    state.update(cx, |state, cx| {
        crate::pipe::handle_client_message(
            state,
            cx,
            tcode_protocol::ClientMessage {
                principal: None,
                id: 3,
                key: None,
                payload: tcode_protocol::ClientPayload::Query(
                    tcode_protocol::Query::ArchivedSessions,
                ),
            },
            tcode_client::attachment::AttachmentPolicy::LOCAL,
        )
    });
    let (archived, _) = cx.run_until_sent(|m| match m {
        HostMessage::QueryResult {
            id: 3,
            result: Ok(QueryResponse::ArchivedSessions(a)),
        } => Some(a.clone()),
        _ => None,
    });
    assert_eq!(
        (archived.revision, archived.sessions[0].title.as_str()),
        (summary_revision, "Archived rename")
    );

    state.dispatch_command(
        cx,
        4,
        Command::MarkSessionRead {
            session_id: "kept".into(),
            through: 1,
        },
    );
    cx.run_until_parked();
    let settings = topic_events(cx, &Topic::Settings);
    assert!(
        matches!(settings.as_slice(), [ServerEvent::LastVisitedChanged(v)] if v.keys().eq(["kept"]))
    );
}

#[test]
fn history_sends_output_previews_and_reads_whole_outputs_on_request() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("history-output-previews");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let preview = tcode_protocol::OUTPUT_PREVIEW_BYTES;
    let tool_output = format!("{}{}", "a".repeat(preview), "é".repeat(50_000));
    let command_output = format!("{}{}", "b".repeat(100_000), "z".repeat(preview));
    let image_content = serde_json::json!([
        {"type":"text", "text":"Dimensions: 1 × 1"},
        {"type":"image", "source":{"type":"base64", "media_type":"image/png", "data":"AQID"}}
    ]);
    let image_output = image_content.to_string();
    let mut image_record = tool_call("image", image_output.clone());
    if let AgentEvent::ItemCompleted(ThreadItem {
        content: ItemContent::ToolCall { image_reads, .. },
        ..
    }) = &mut image_record.event
    {
        *image_reads = agent::ToolOutput::from_content(&image_content).images;
    }
    let records = vec![
        tool_call("tool", tool_output.clone()),
        stored(
            2,
            ev::completed(item::cmd_done("command", "make", &command_output, Some(0))),
        ),
        tool_call("small", "ok".into()),
        image_record,
    ];
    state.update(cx, |state, _| {
        state
            .event_records
            .insert("outputs".into(), session_log(records.clone()));
        let sent = extract!(
            events_reply(state, &sub_session("outputs", None)).event,
            ServerEvent::SessionSnapshot { records: sent, .. } => sent
        );
        let head = extract!(
            &sent[0].event,
            AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { output: Some(head), .. }, .. }) => head
        );
        assert_eq!(
            (head.as_str(), sent[0].elided),
            ("a".repeat(preview).as_str(), Some(tool_output.len() as u64))
        );
        let tail = extract!(
            &sent[1].event,
            AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::CommandExecution { output: tail, .. }, .. }) => tail
        );
        assert_eq!(
            (tail.as_str(), sent[1].elided),
            (
                "z".repeat(preview).as_str(),
                Some(command_output.len() as u64)
            )
        );
        assert_eq!(sent[2], records[2]);
        let image_reads = extract!(
            &sent[3].event,
            AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { image_reads, .. }, .. }) => image_reads
        );
        assert!(!serde_json::to_string(&sent[3]).unwrap().contains("AQID"));
        let log = &state.event_records["outputs"];
        assert_eq!(
            log.item_output("outputs", "image").unwrap(),
            QueryResponse::ItemOutput(image_output.clone())
        );
        assert_eq!(
            (image_reads.len(), image_reads[0].media_type.as_str()),
            (1, "image/png")
        );
        assert!(image_reads[0].data_base64.is_empty());
        assert_eq!(
            log.item_image("image", 0, None).unwrap().read().unwrap(),
            QueryResponse::FileBytes(vec![1, 2, 3])
        );
        assert!(log.item_image("image", 1, None).is_err());
        assert_eq!(
            Timeline::fold_events(sent).elided_outputs,
            HashMap::from([
                ("tool".into(), tool_output.len() as u64),
                ("command".into(), command_output.len() as u64),
                ("image".into(), image_output.len() as u64),
            ])
        );
        assert_eq!(
            log.item_output("outputs", "tool").unwrap(),
            QueryResponse::ItemOutput(tool_output)
        );
        assert_eq!(
            log.item_output("outputs", "command").unwrap(),
            QueryResponse::ItemOutput(command_output)
        );
        assert_eq!(
            log.item_output("outputs", "missing").unwrap_err().code,
            "unknown_item_output"
        );
    });
}

#[test]
fn a_whole_output_is_sent_when_the_clients_line_holds_it() {
    use tcode_client::attachment::AttachmentPolicy;
    use tcode_protocol::MAX_LINE_BYTES;

    let cx = &mut TestAppContext::default();
    let store = TestStore::new("whole-output-line");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let long = "a".repeat(MAX_LINE_BYTES / 2 + 1);
    let escapes = "\u{1b}".repeat(MAX_LINE_BYTES / 4);
    state.update(cx, |state, _| {
        state.event_records.insert(
            "outputs".into(),
            session_log([
                tool_call("long", long.clone()),
                tool_call("escapes", escapes.clone()),
            ]),
        );
    });
    let mut read = |id: u64, item_id: &str, policy: AttachmentPolicy| {
        raw_msg(
            &state,
            cx,
            id,
            tcode_protocol::ClientPayload::Query(read_item_q("outputs", item_id)),
            policy,
        );
        cx.run_until_sent(|m| match m {
            HostMessage::QueryResult { id: r, result } if *r == id => Some(result.clone()),
            _ => None,
        })
        .0
    };
    assert_eq!(
        read(2, "long", AttachmentPolicy::network()),
        Ok(QueryResponse::ItemOutput(long))
    );
    assert_eq!(
        read(3, "escapes", AttachmentPolicy::LOCAL),
        Ok(QueryResponse::ItemOutput(escapes))
    );
    assert_eq!(
        read(4, "escapes", AttachmentPolicy::network())
            .unwrap_err()
            .code,
        "item_output_too_large"
    );
}

#[test]
fn superseded_turn_changes_cross_without_diffs() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("history-turn-changes");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let update = |diff: &str| {
        let patch =
            format!("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-{diff}\n+{diff}!\n");
        stored(
            1,
            AgentEvent::TurnChangesUpdated {
                turn_id: "turn".into(),
                changes: agent::file_changes_from_unified_diff(&patch).changes,
                completeness: agent::ChangeCompleteness::Exact,
            },
        )
    };
    let records = vec![
        stored(0, ev::turn_started("turn")),
        update("first"),
        tool_call("between", "ok".into()),
        update("last"),
    ];
    state.update(cx, |state, _| {
        state
            .event_records
            .insert("changes".into(), session_log(records.clone()));
        let sent = extract!(
            state.event_records["changes"].history_page(4, 200, None),
            QueryResponse::SessionHistoryPage { records: sent, .. } => sent
        );
        let changes =
            extract!(&sent[1].event, AgentEvent::TurnChangesUpdated { changes, .. } => changes);
        assert!(changes.iter().all(|c| c.diff.is_none()));
        assert_eq!(sent[3], records[3]);
        assert_eq!(Timeline::fold_events(sent), Timeline::fold_events(records));
    });
}

#[test]
fn an_appended_snapshot_drops_the_superseded_ones_diffs_in_the_same_commit() {
    for (label, gap, rewritten) in [
        ("blank", "\n", true),
        ("undecodable", "{not valid json}\n", false),
    ] {
        let cx = &mut TestAppContext::default();
        let store = TestStore::new("append-supersedes");
        stored_thread(
            &store,
            "thread",
            ProviderKind::Codex,
            &store.root().join("thread"),
            |_| {},
        );
        let replace =
            tcode_services::store::Mutation::replace_event_log("thread", gap.as_bytes().to_vec());
        store.apply(&[replace]).unwrap();
        let (state, providers) = played_host(cx, &store);
        cx.run_until(|_| store.turn_index("thread").unwrap().is_some());
        let provider = first_turn(&state, cx, &providers, "thread", 0);
        let snapshot = |diff: &str| AgentEvent::TurnChangesUpdated {
            turn_id: "turn".into(),
            changes: vec![agent::FileChange {
                path: "f".into(),
                kind: agent::FileChangeKind::Modify,
                diff: Some(diff.into()),
            }],
            completeness: agent::ChangeCompleteness::Exact,
        };
        provider.play(["-a\n+b\n", "-a\n+c\n", "-a\n+d\n"].map(snapshot));
        provider.fence(cx, "thread");
        cx.run_until_parked();
        let diffs: Vec<bool> = store
            .read_events("thread")
            .unwrap()
            .iter()
            .filter_map(|r| match &r.event {
                AgentEvent::TurnChangesUpdated { changes, .. } => Some(changes[0].diff.is_some()),
                _ => None,
            })
            .collect();
        assert_eq!(
            diffs,
            if rewritten {
                [false, false, true]
            } else {
                [true, true, true]
            },
            "{label}"
        );
        assert!(
            String::from_utf8(store.read_event_log("thread").unwrap())
                .unwrap()
                .starts_with(gap),
            "{label}"
        );
        assert_eq!(
            cx.seen().timeline("thread"),
            Timeline::fold_events(store.read_events("thread").unwrap()),
            "{label}"
        );
    }
}

#[test]
fn the_storage_pass_drops_superseded_diffs_of_every_stored_thread() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("diff-pass");
    let started = "{\"ts\":1,\"event\":{\"type\":\"turn_started\",\"turn_id\":\"t\"}}\n";
    let completed = "{\"ts\":4,\"event\":{\"type\":\"turn_completed\",\"turn_id\":\"t\",\"status\":\"completed\",\"usage\":null}}\n";
    let log = format!(
        "{started}{}{}{completed}",
        stored_snapshot(2, "t", "-a\n+b\n"),
        stored_snapshot(3, "t", "-a\n+c\n")
    );
    let passed = format!(
        "{started}{}{}{completed}",
        stored_snapshot(2, "t", ""),
        stored_snapshot(3, "t", "-a\n+c\n")
    );
    for id in ["cold", "open"] {
        let mut meta = SessionMeta::new(ProviderKind::Codex, store.root().clone(), None);
        meta.id = id.into();
        let m = [
            tcode_services::store::Mutation::upsert_meta(meta),
            tcode_services::store::Mutation::replace_event_log(id, log.clone().into_bytes()),
        ];
        store.apply(&m).unwrap();
    }
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.update(cx, |s, cx| {
        s.select_session("open", cx);
        s.start_storage_pass(cx);
    });
    cx.run_until(|s| s.storage_pass.is_none() && s.store.threads_to_compact().unwrap().is_empty());
    for id in ["cold", "open"] {
        assert_eq!(
            String::from_utf8(store.read_event_log(id).unwrap()).unwrap(),
            passed,
            "{id}"
        );
    }
    drop(state);
    let cx = &mut TestAppContext::default();
    let restarted = cx.new_entity(TestClientState::new((*store).clone()));
    assert!(store.threads_to_compact().unwrap().is_empty());
    restarted.update(cx, |s, cx| s.start_storage_pass(cx));
    cx.run_until(|s| s.storage_pass.is_none());
    for id in ["cold", "open"] {
        assert_eq!(
            String::from_utf8(store.read_event_log(id).unwrap()).unwrap(),
            passed,
            "{id}"
        );
    }
}

#[test]
fn clients_hear_of_the_move_of_an_older_builds_threads_only_while_it_runs() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("storage-migration");
    let mut log = String::new();
    for turn in 0..3 {
        log.push_str(&format!(
            "{{\"ts\":{turn},\"event\":{{\"type\":\"turn_started\",\"turn_id\":\"t{turn}\"}}}}\n"
        ));
        log.push_str(&format!("{{\"ts\":{turn},\"event\":{{\"type\":\"turn_completed\",\"turn_id\":\"t{turn}\",\"status\":\"completed\",\"usage\":null}}}}\n"));
    }
    std::fs::write(store.root().join("older.jsonl"), log).unwrap();
    let legacy = serde_json::json!({"projects": [], "sessions": [{"id": "older", "title": "Older", "provider": "codex", "cwd": "/work", "created_at": 1, "updated_at": 2}]});
    std::fs::write(store.root().join("sessions.json"), legacy.to_string()).unwrap();
    assert!(store.needs_migration().unwrap());
    store
        .migrate(|_| {}, &std::sync::atomic::AtomicBool::new(false))
        .unwrap();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let migration = |m: &HostMessage| match m {
        HostMessage::Event(EventEnvelope {
            request_id,
            topic: Topic::StorageMigration,
            event: ServerEvent::StorageMigrationReplaced(mig),
        }) => Some((*request_id, mig.clone())),
        _ => None,
    };
    let sub = tcode_protocol::ClientPayload::Subscribe(Subscription::new(Topic::StorageMigration));
    state.deliver(cx, 1, sub.clone());
    let (reply, _) = cx.run_until_sent(migration);
    assert_eq!(reply, (Some(1), None));

    state.update(cx, |s, cx| s.start_storage_pass(cx));
    let pushed = loop {
        cx.run_next();
        if let Some(p) = cx.drain_outgoing().iter().find_map(migration) {
            break p;
        }
    };
    let (None, Some(running)) = pushed else {
        panic!("move not pushed: {pushed:?}");
    };
    assert!(
        running.moved < running.total && !running.waiting_for_space,
        "{running:?}"
    );
    state.deliver(cx, 2, sub.clone());
    assert_eq!(
        cx.drain_outgoing().iter().find_map(migration),
        Some((Some(2), Some(running)))
    );
    let (finished, _) =
        cx.run_until_sent(|m| migration(m).filter(|(r, mig)| r.is_none() && mig.is_none()));
    assert_eq!(finished, (None, None));
    cx.run_until(|s| s.storage_pass.is_none());
    assert_eq!(store.move_progress().unwrap(), None);
    state.deliver(cx, 3, sub);
    assert_eq!(cx.run_until_sent(migration).0, (Some(3), None));
}

#[test]
fn a_completion_drops_the_deltas_it_repeats_in_the_same_commit() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("completion-supersedes");
    for id in ["held", "cold"] {
        stored_thread(
            &store,
            id,
            ProviderKind::Codex,
            &store.root().join(id),
            |_| {},
        );
    }
    let cmd_out = "x".repeat(40);
    let events = [
        ev::delta("a", agent::DeltaKind::AssistantText, "Hel"),
        ev::delta("a", agent::DeltaKind::AssistantText, "lo"),
        ev::assistant("a", "Hello"),
        ev::delta("c", agent::DeltaKind::CommandOutput, &cmd_out),
        ev::completed(item::cmd_done("c", "ls", "xxxx… 36 bytes omitted", Some(0))),
        completed_turn("t"),
    ];
    let started = ev::turn_started("t");
    for (ts, event) in std::iter::once(&started).chain(&events).enumerate() {
        store.append_event("cold", ts as u64, event).unwrap();
    }
    assert!(
        store
            .threads_to_compact()
            .unwrap()
            .contains(&"cold".to_owned())
    );
    let (state, providers) = played_host(cx, &store);
    first_turn(&state, cx, &providers, "held", 0).play(events.clone());
    cx.run_until_seen(|view| has_record(view, "held", is_turn_end));
    cx.run_until_parked();
    let deltas = |id: &str| {
        store
            .read_events(id)
            .unwrap()
            .into_iter()
            .filter_map(|r| match r.event {
                AgentEvent::Delta { item_id, text, .. } => Some((item_id, text)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let kept = vec![("a".to_string(), String::new()), ("c".to_string(), cmd_out)];
    assert_eq!(deltas("held"), kept);
    assert_eq!(deltas("cold").len(), 3);
    assert_eq!(
        cx.seen().timeline("held"),
        Timeline::fold_events(store.read_events("held").unwrap())
    );
    state.update(cx, |s, cx| s.start_storage_pass(cx));
    cx.run_until(|_| store.threads_to_compact().unwrap().is_empty());
    assert_eq!(deltas("cold"), kept);
    let fold = |id: &str| -> Vec<_> {
        Timeline::fold_events(store.read_events(id).unwrap())
            .entries
            .into_iter()
            .map(|e| e.content.clone())
            .filter(|c| {
                matches!(
                    c,
                    EntryContent::Item(
                        ItemContent::AssistantMessage { .. } | ItemContent::CommandExecution { .. }
                    )
                )
            })
            .collect()
    };
    assert_eq!(fold("cold"), fold("held"));
}

#[test]
fn history_windows_are_byte_budgeted() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("history-window-bytes");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let records: Vec<StoredEvent> = (0..200)
        .map(|i| stored(i, warn(&"w".repeat(10 * 1024))))
        .collect();
    state.update(cx, |state, _| {
        state
            .event_records
            .insert("wide".into(), session_log(records.clone()));
        let mut snapshot = events_reply(state, &sub_session("wide", None));
        snapshot.request_id = Some(u64::MAX);
        let line = tcode_protocol::encode_line(&HostMessage::Event(snapshot.clone())).unwrap();
        assert!(line.len() <= tcode_protocol::SESSION_WINDOW_BYTES);
        let (from, end, sent, truncated) = extract!(
            snapshot.event,
            ServerEvent::SessionSnapshot { from, end, records: sent, truncated, .. } => (from, end, sent, truncated)
        );
        assert!(truncated && end == 200 && sent.len() > 40);
        assert_eq!(sent, records[from as usize..]);
        let mut huge = records;
        huge[199].event = warn(&"w".repeat(2 * tcode_protocol::SESSION_WINDOW_BYTES));
        state
            .event_records
            .insert("wide".into(), session_log(huge.clone()));
        let (from, sent) = extract!(
            state.event_records["wide"].history_page(200, 200, Some(tcode_protocol::MAX_LINE_BYTES)),
            QueryResponse::SessionHistoryPage { from, records: sent, .. } => (from, sent)
        );
        assert_eq!((from, sent.len()), (199, 1));
        let huge_len = serde_json::to_vec(&state.event_records["wide"].records()[199])
            .unwrap()
            .len() as u64;
        let (from, sent) = extract!(
            state.event_records["wide"].history_page(200, 200, Some(2 * tcode_protocol::SESSION_WINDOW_BYTES)),
            QueryResponse::SessionHistoryPage { from, records: sent, .. } => (from, sent)
        );
        assert!(sent.len() > 40);
        assert_eq!(
            sent.last().unwrap(),
            &stored(
                199,
                AgentEvent::RecordWithheld {
                    bytes: huge_len,
                    row: Some(199)
                }
            )
        );
        assert_eq!(sent[..sent.len() - 1], huge[from as usize..199]);
    });
}

#[test]
fn store_writer_commits_a_waiting_delta_on_its_own_and_at_shutdown() {
    let store = TestStore::new("tcode-delta-window");
    let (failures, _failures) = smol::channel::unbounded();
    let clock = test_clock();
    let writer = StoreWriter::new(
        (*store).clone(),
        SettingsStore::new(store.root().clone()),
        failures,
        clock.host_clock(),
    );
    let (writes, queue) = smol::channel::unbounded();
    let writer = std::thread::spawn(move || writer.run(queue));
    let delta = |text: &str| StoreWrite::AppendEvent {
        id: "streaming".into(),
        ts: 1,
        author: None,
        origin: None,
        event: Box::new(ev::delta("answer", agent::DeltaKind::AssistantText, text)),
        streams: None,
        metas: Vec::new(),
    };
    let texts = || -> Vec<String> {
        store
            .read_events("streaming")
            .unwrap()
            .into_iter()
            .map(|s| match s.event {
                AgentEvent::Delta { text, .. } => text,
                other => panic!("unexpected record {other:?}"),
            })
            .collect()
    };
    writes.send_blocking(delta("first")).unwrap();
    smol::block_on(clock.advance_to_next_timer());
    writes.send_blocking(delta(" second")).unwrap();
    smol::block_on(clock.next_timer());
    assert_eq!(texts(), ["first"]);
    drop(writes);
    writer.join().unwrap();
    assert_eq!(texts(), ["first", " second"]);
}

#[test]
fn clients_opening_a_cold_thread_through_the_mux_get_each_record_once() {
    use crate::pipe::{HostServices, spawn_host};
    use tcode_client::HostLink;

    let root = TestStore::new("cold-open-mux");
    open_stored_session(&root, "cold");
    for index in 0..3 {
        root.append_event("cold", index, &warn(&format!("persisted {index}")))
            .unwrap();
    }
    let persisted = root.read_events("cold").unwrap();
    let provider = scripted_provider(ProviderKind::ClaudeCode);
    let host = spawn_host(
        (*root).clone(),
        HostServices {
            provider_launcher: provider.launcher.clone(),
            ..HostServices::default()
        },
    )
    .unwrap();
    let mux = tcode_traverse::HostMux::new(host.attachments.clone(), host.from_host.clone());
    let clients: Vec<HostLink> = (0..2).map(|_| connect_mux_link(&mux)).collect();
    clients[0]
        .subscribe(Subscription::new(Topic::SessionStatus {
            session_id: "cold".into(),
        }))
        .unwrap();
    let turn = Command::SendTurn {
        session_id: "cold".into(),
        text: "go".into(),
        attachment_paths: Vec::new(),
    };
    clients[0].command_blocking(turn).unwrap();
    assert!(matches!(
        crate::app::next_command_blocking(&provider.commands),
        Ok(SessionCommand::SendTurn { .. })
    ));
    for link in &clients {
        link.subscribe(sub_session("cold", None)).unwrap();
    }
    provider.events.try_send(warn("first live")).unwrap();
    for link in &clients {
        let mut received = Vec::new();
        let events = link.events();
        smol::block_on(async {
            let mut has_window = false;
            while received.len() < persisted.len() + 1 {
                let event = events.recv().await.expect("host delivers thread").event;
                if let Some(window) = window_of(&event) {
                    assert!(!has_window && window.0 == 0);
                    received.extend(window.2);
                    has_window = true;
                } else if let ServerEvent::SessionEvent(record) = event {
                    assert!(has_window, "baseline precedes live records");
                    received.push(record);
                } else if !matches!(event, ServerEvent::SessionStatusReplaced(_)) {
                    panic!("unexpected {event:?}");
                }
            }
            link.query(tcode_protocol::Query::Ping).await.unwrap();
            assert!(
                std::iter::from_fn(|| events.try_recv().ok()).all(|e| !matches!(
                    e.event,
                    ServerEvent::SessionEvent(_) | ServerEvent::SessionSnapshot { .. }
                ))
            );
        });
        assert_eq!(&received[..persisted.len()], persisted.as_slice());
        assert!(
            matches!(&received.last().unwrap().event, AgentEvent::Warning { message } if message == "first live")
        );
    }
    clients[0].shutdown_blocking().unwrap();
    for link in clients {
        link.close();
    }
    host.to_host.close();
    host.stopped.recv_blocking().unwrap();
}

#[test]
fn a_cold_thread_left_before_its_log_is_read_sends_no_window() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("cold-left");
    open_stored_session(&store, "left");
    persist_streamed_turns(&store, "left", 2);
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    state.deliver(cx, 1, sub_payload("left", None));
    state.deliver(
        cx,
        2,
        tcode_protocol::ClientPayload::Unsubscribe(sub_session("left", None)),
    );
    state.read(|s| assert!(s.log_hydrations.contains_key("left")));
    let mut messages = cx
        .run_until_sent(|m| matches!(m, HostMessage::Ack { id: 1, .. }).then_some(()))
        .1;
    cx.run_until(|s| s.log_hydrations.is_empty());
    messages.extend(cx.drain_outgoing());
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, HostMessage::Ack { id: 2, .. }))
    );
    assert!(!messages.iter().any(|m| matches!(
        m,
        HostMessage::Event(EventEnvelope {
            topic: Topic::SessionEvents { .. },
            ..
        })
    )));
}

#[test]
fn pages_and_outputs_of_a_thread_nobody_opened_are_read_from_its_log() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("cold-queries");
    open_stored_session(&store, "cold");
    let mut records = persist_streamed_turns(&store, "cold", 2);
    let output = "o".repeat(2 * tcode_protocol::OUTPUT_PREVIEW_BYTES);
    let tool = tool_call("tool", output.clone());
    store.append_event("cold", 5000, &tool.event).unwrap();
    records.push(tool);
    let total = records.len() as u64;
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let (end, page) = extract!(
        state.query(cx, page_q("cold", total, 200)),
        Ok(QueryResponse::SessionHistoryPage { end, records: page, .. }) => (end, page)
    );
    assert_eq!(end, total);
    assert!(matches!(&page.last().unwrap().event, AgentEvent::ItemCompleted(i) if i.id == "tool"));
    assert_eq!(
        state.query(cx, read_item_q("cold", "tool")).unwrap(),
        QueryResponse::ItemOutput(output)
    );
    cx.run_until(|s| s.log_hydrations.is_empty());
}

#[test]
fn a_child_completing_while_its_log_is_read_reports_that_turn() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("child-completing-while-read");
    stored_thread(
        &store,
        "child",
        ProviderKind::Codex,
        &store.root().join("child"),
        |_| {},
    );
    persist_streamed_turns(&store, "child", 1);
    let fleet = Fleet::new(cx, &store, ProviderKind::Codex, &["child"], |_| {});
    fleet.child("child").play([
        report_result_event("rep-new", "the new report"),
        persisted_assistant_event("the new answer"),
        completed_turn("turn-1"),
    ]);
    let callback = fleet.lead.next_steer(cx);
    assert!(
        callback.starts_with("[orchestrate] thread child")
            && callback.ends_with("\nthe new report")
    );
}

#[test]
fn a_message_with_an_unreadable_attachment_is_not_sent() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("unreadable-attachment");
    stored_thread(
        &store,
        "thread",
        ProviderKind::Codex,
        &store.root().join("thread"),
        |_| {},
    );
    let (state, providers) = played_host(cx, &store);
    let provider = first_turn(&state, cx, &providers, "thread", 0);
    provider.play([completed_turn("turn")]);
    cx.run_until_seen(|v| v.status("thread").running_turn.is_none());
    let readable = store.root().join("readable.png");
    std::fs::write(&readable, b"png").unwrap();
    let missing = store.root().join("missing.png");
    let turn = Command::SendTurn {
        session_id: "thread".into(),
        text: "what is in these?".into(),
        attachment_paths: vec![readable, missing.clone()],
    };
    let _ = state.command(cx, turn);
    cx.run_until_seen(|v| {
        v.notifications().iter().any(|n| {
            matches!(n, RuntimeEvent::Error(RuntimeError::External(e)) if e.starts_with(&missing.display().to_string()))
        })
    });
    assert!(next_command(&provider.commands).is_err());
    assert!(cx.seen().status("thread").queued_messages.is_empty());
}

#[test]
fn message_origins_survive_queue_acknowledgement_and_callback_steering() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("message-origin");
    let fleet = Fleet::new(cx, &store, ProviderKind::Codex, &["child"], |_| {});
    fleet.child("child").play([
        report_result_event("rep-1", "agent completion"),
        completed_turn("turn-1"),
    ]);
    let request_id = extract!(
        fleet.lead.next_command(cx),
        SessionCommand::Steer { request_id, .. } => request_id
    );
    fleet.lead.play([
        AgentEvent::SteerAccepted { request_id },
        AgentEvent::SteerRequested {
            request_id: "provider-reply".into(),
            text: "A".into(),
            attachments: vec![],
        },
    ]);
    fleet.lead.fence(cx, "parent");
    let messages: Vec<_> = cx
        .seen()
        .records("parent")
        .iter()
        .filter(|r| {
            matches!(
                r.event,
                AgentEvent::ItemCompleted(ThreadItem {
                    content: ItemContent::UserMessage { .. },
                    ..
                }) | AgentEvent::SteerRequested { .. }
            )
        })
        .cloned()
        .collect();
    assert_eq!(
        messages.iter().map(|r| r.origin).collect::<Vec<_>>(),
        [Some(MessageOrigin::Human), Some(MessageOrigin::Agent), None]
    );
    let fold = |r: &StoredEvent| tcode_core::settlement::ThreadActivity::fold_stored([r], false);
    assert_eq!(fold(&messages[1]).last_human_message_at, None);
    assert_eq!(fold(&messages[2]).last_human_message_at, messages[2].ts);
}

#[test]
fn cold_item_reads_match_folded_streams_and_reused_ids() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("cold-items");
    open_stored_session(&store, "items");
    let fixture = r#"{"type":"turn_started","turn_id":"one"}
{"type":"item_started","id":"c\u006dd","content":{"kind":"command_execution","command":"make","output":"","exit_code":null,"status":"in_progress"}}
{"type":"delta","item_id":"cmd","kind":"command_output","text":"abc"}
{"type":"delta","item_id":"cmd","kind":"command_output","text":"def"}
{"type":"item_updated","id":"cmd","content":{"kind":"command_execution","command":"make","output":"abc","exit_code":null,"status":"in_progress"}}
{"type":"item_completed","id":"cmd","content":{"kind":"command_execution","command":"make","output":"","exit_code":0,"status":"completed"}}
{"type":"item_completed","id":"image","content":{"kind":"image_read","path":"fixture.png","image":{"media_type":"image/png","data_base64":"AQID","source_path":null}}}
{"type":"turn_completed","turn_id":"one","status":"completed","usage":null}
{"type":"turn_started","turn_id":"two"}
{"type":"delta","item_id":"reused","kind":"command_output","text":"old"}
{"type":"turn_completed","turn_id":"two","status":"completed","usage":null}
{"type":"turn_started","turn_id":"three"}
{"type":"turn_checkpoint","turn_id":"three","checkpoint_id":"rewound"}
{"type":"delta","item_id":"reused","kind":"command_output","text":"new"}
{"type":"delta","item_id":"removed","kind":"command_output","text":"gone"}
{"type":"turn_completed","turn_id":"three","status":"completed","usage":null}
"#;
    let rep =
        tcode_services::store::Mutation::replace_event_log("items", fixture.as_bytes().to_vec());
    store.apply(&[rep]).unwrap();
    store.backfill_thread_activity(&["items".into()]).unwrap();
    let whole = SessionLog::new(store.read_log("items").unwrap());
    let read = store.snapshot_log("items").unwrap();
    assert!(
        read.read_item("reused").unwrap().is_none() && read.read_item("removed").unwrap().is_some()
    );
    let targeted = SessionLog::new(read.read_item("cmd").unwrap().expect("physical turn"));
    assert_eq!(
        targeted.item_output("items", "cmd").unwrap(),
        QueryResponse::ItemOutput("abcdef".into())
    );
    assert_eq!(
        targeted.item_output("items", "cmd"),
        whole.item_output("items", "cmd")
    );
    let targeted = SessionLog::new(read.read_item("image").unwrap().unwrap());
    assert_eq!(
        serde_json::to_value(
            targeted
                .item_image("image", 0, None)
                .unwrap()
                .read()
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(whole.item_image("image", 0, None).unwrap().read().unwrap()).unwrap()
    );
    drop(read);
    let rewind_fixture = format!(
        "{fixture}{}\n",
        r#"{"type":"rewind_completed","checkpoint_id":"rewound","mode":"conversation","prefill":null}"#
    );
    let r =
        tcode_services::store::Mutation::replace_event_log("rewound", rewind_fixture.into_bytes());
    store.apply(&[r]).unwrap();
    open_stored_session(&store, "rewound");
    store.backfill_thread_activity(&["rewound".into()]).unwrap();
    let read = store.snapshot_log("rewound").unwrap();
    assert!(read.read_item("removed").unwrap().is_none());
    assert!(
        SessionLog::new(store.read_log("rewound").unwrap())
            .item_output("rewound", "removed")
            .is_err()
    );
    drop(read);
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    for item in ["reused", "cmd"] {
        assert_eq!(
            state.query(cx, read_item_q("items", item)).unwrap(),
            whole.item_output("items", item).unwrap()
        );
    }
}

#[test]
fn an_unindexed_cold_thread_opens_through_hydration() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("unindexed-history");
    open_stored_session(&store, "legacy");
    let raw = include_bytes!("../../../../services/src/store/fixtures/turn-index.jsonl").to_vec();
    store
        .apply(&[tcode_services::store::Mutation::replace_event_log(
            "legacy", raw,
        )])
        .unwrap();
    assert!(store.turn_index("legacy").unwrap().is_none());
    let whole = SessionLog::new(store.read_log("legacy").unwrap());
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let window = window_reply(&state, cx, 1, "legacy", None);
    assert_eq!(
        window,
        window_of(&whole.events_window(&sub_session("legacy", None), None)).unwrap()
    );
    let page = state.query(cx, page_q("legacy", window.1, 200)).unwrap();
    assert_eq!(page, whole.history_page(window.1, 200, None));
    assert!(store.turn_index("legacy").unwrap().is_none());
}

use super::*;
use serde_json::json;

fn state() -> State {
    State::new(ProviderKind::Acp, PathBuf::from("/tmp/tcode-acp-test"))
}

fn update(json: Value) -> acp::SessionUpdate {
    serde_json::from_value(json).expect("valid session/update payload")
}

fn apply(state: &mut State, value: Value) -> Vec<AgentEvent> {
    state.apply_update(update(value))
}

fn test_client(cwd: PathBuf) -> (Client, smol::channel::Receiver<AgentEvent>) {
    let (events, received) = smol::channel::unbounded();
    let (turn_tx, _turn_done) = smol::channel::unbounded();
    let client = Client {
        events,
        state: Arc::new(Mutex::new(State::new(ProviderKind::Acp, cwd))),
        turn_tx,
    };
    (client, received)
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_start_its_agent_never_answers_ends_when_the_session_stops() {
    use std::io::BufRead as _;

    const ROLE: &str = "TCODE_TEST_SILENT_AGENT";
    const NAME: &str =
        "acp_session::tests::a_start_its_agent_never_answers_ends_when_the_session_stops";
    if let Ok(port) = std::env::var(ROLE) {
        let mut stdin = std::io::stdin().lock();
        let mut initialize = String::new();
        stdin.read_line(&mut initialize).unwrap();
        std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
        let _ = std::io::copy(&mut stdin, &mut std::io::sink());
        return;
    }
    let asked = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = asked.local_addr().unwrap().port().to_string();
    let processes = crate::SessionProcesses::default();
    let opts = SessionOptions {
        cwd: std::env::temp_dir(),
        model: None,
        resume: None,
        fork: None,
        binary_path: None,
        option_selections: Vec::new(),
        mcp_servers: Vec::new(),
        launch_env: crate::LaunchEnv::default(),
        extra_args: Vec::new(),
        acp: Some(crate::AcpAgent {
            id: "silent".into(),
            name: "Silent".into(),
            launch: crate::AcpLaunch::Binary {
                command: std::env::current_exe().unwrap(),
                args: vec!["--exact".into(), NAME.into(), "--quiet".into()],
                env: vec![(ROLE.into(), port)],
            },
        }),
        instructions: None,
        processes: processes.clone(),
        clock: Default::default(),
        worktrees: Vec::new(),
        write_journal: None,
    };
    let start = smol::spawn(crate::start_session(ProviderKind::Acp, opts));
    asked.accept().unwrap();
    processes.stop();
    assert!(smol::block_on(start).is_err());
}

#[test]
fn prompt_acceptance_follows_the_complete_stdio_write() {
    smol::block_on(async {
        use smol::prelude::*;

        let pending = Arc::new(Mutex::new(VecDeque::from([41])));
        let (events, received) = smol::channel::unbounded();
        let inner = smol::io::Cursor::new(Vec::new());
        let mut writer = ObservedWriter::new(inner, pending.clone(), events);

        writer
            .write_all(
                br#"{"jsonrpc":"2.0","method":"initialize"}
"#,
            )
            .await
            .unwrap();
        writer
            .write_all(br#"{"jsonrpc":"2.0","method":"session/prompt"}"#)
            .await
            .unwrap();
        assert!(
            received.try_recv().is_err(),
            "an incomplete line must not ack"
        );

        writer.write_all(b"\n").await.unwrap();
        assert!(matches!(
            received.recv().await.unwrap(),
            AgentEvent::TurnAccepted { delivery_id: 41 }
        ));
    });
}

#[test]
fn streamed_text_keeps_block_identity_across_reasoning_and_ignores_user_echoes() {
    let mut state = state();
    let mut previous = None;
    for (kind, wire_kind, chunks, expected) in [
        (
            DeltaKind::AssistantText,
            "agent_message_chunk",
            ["Hel", "lo"],
            "Hello",
        ),
        (
            DeltaKind::ReasoningText,
            "agent_thought_chunk",
            ["Think", "ing"],
            "Thinking",
        ),
        (
            DeltaKind::AssistantText,
            "agent_message_chunk",
            ["An", "swer"],
            "Answer",
        ),
    ] {
        let mut id = None;
        for chunk in chunks {
            let mut events = state
                .apply_update(update(json!({
                    "sessionUpdate": wire_kind, "content": {"type":"text", "text":chunk}
                })))
                .into_iter();
            if let Some((previous_id, previous_kind, previous_text)) = previous.take() {
                let Some(AgentEvent::ItemCompleted(item)) = events.next() else {
                    panic!("changing text kind must complete the previous block");
                };
                assert_eq!(item.id, previous_id);
                match (previous_kind, item.content) {
                    (DeltaKind::AssistantText, ItemContent::AssistantMessage { text, .. })
                    | (DeltaKind::ReasoningText, ItemContent::Reasoning { text }) => {
                        assert_eq!(text, previous_text)
                    }
                    other => panic!("wrong completed block: {other:?}"),
                }
            }
            let Some(AgentEvent::Delta {
                item_id,
                kind: actual_kind,
                text,
            }) = events.next()
            else {
                panic!("text chunk must stream a delta");
            };
            assert_eq!(actual_kind, kind);
            assert_eq!(text, chunk);
            if let Some(id) = &id {
                assert_eq!(&item_id, id);
            }
            id = Some(item_id);
            assert!(events.next().is_none());
            assert!(state.apply_update(update(json!({
                    "sessionUpdate":"user_message_chunk", "content":{"type":"text", "text":"prompt echo"}
                }))).is_empty());
        }
        previous = Some((id.unwrap(), kind, expected));
    }
    let (id, _, expected) = previous.unwrap();
    assert!(matches!(state.flush_text().as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem { id: actual_id, content: ItemContent::AssistantMessage { text, .. }, .. })]
                if actual_id == &id && text == expected));
    assert!(state.flush_text().is_empty());
}

#[test]
fn restarted_sessions_assign_distinct_text_block_ids() {
    let emit = |wire_kind: &str, text: &str| {
        let mut state = state();
        let events = state.apply_update(update(json!({
            "sessionUpdate": wire_kind,
            "content": { "type": "text", "text": text }
        })));
        match events.as_slice() {
            [AgentEvent::Delta { item_id, .. }] => item_id.clone(),
            other => panic!("expected one delta, got {other:?}"),
        }
    };
    assert_ne!(
        emit("agent_thought_chunk", "First"),
        emit("agent_thought_chunk", "Second")
    );
    assert_ne!(
        emit("agent_message_chunk", "First"),
        emit("agent_message_chunk", "Second")
    );
}

#[test]
fn execute_tool_call_maps_to_a_command_execution() {
    let mut state = state();
    let events = state.apply_update(update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "t1",
        "title": "Run tests",
        "kind": "execute",
        "status": "in_progress",
        "rawInput": { "command": "cargo test" }
    })));
    match &events[0] {
        AgentEvent::ItemStarted(item) => {
            assert_eq!(item.id, "t1");
            match &item.content {
                ItemContent::CommandExecution {
                    command, status, ..
                } => {
                    assert_eq!(command, "cargo test");
                    assert_eq!(*status, ItemStatus::InProgress);
                }
                other => panic!("expected CommandExecution, got {other:?}"),
            }
        }
        other => panic!("expected ItemStarted, got {other:?}"),
    }

    let events = state.apply_update(update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "t1",
        "status": "completed",
        "content": [{ "type": "content", "content": { "type": "text", "text": "ok" } }],
        "rawOutput": { "exitCode": 0 }
    })));
    match &events[0] {
        AgentEvent::ItemCompleted(item) => match &item.content {
            ItemContent::CommandExecution {
                command,
                input: _,
                output,
                exit_code,
                status,
            } => {
                assert_eq!(command, "cargo test", "rawInput must survive the patch");
                assert_eq!(output, "ok");
                assert_eq!(*exit_code, Some(0));
                assert_eq!(*status, ItemStatus::Completed);
            }
            other => panic!("expected CommandExecution, got {other:?}"),
        },
        other => panic!("expected ItemCompleted, got {other:?}"),
    }
}

#[test]
fn file_tools_preserve_operation_kind_and_render_available_change_evidence() {
    for (kind, old, new, operation, diff) in [
        (
            "edit",
            Some("same\nbefore\nend\n"),
            "same\nafter\nend\n",
            FileChangeKind::Modify,
            "--- a/file.rs\n+++ b/file.rs\n@@ -1,3 +1,3 @@\n same\n-before\n+after\n end\n",
        ),
        (
            "edit",
            None,
            "new\n",
            FileChangeKind::Create,
            "--- /dev/null\n+++ b/file.rs\n@@ -0,0 +1,1 @@\n+new\n",
        ),
        (
            "edit",
            Some(""),
            "new\n",
            FileChangeKind::Create,
            "--- /dev/null\n+++ b/file.rs\n@@ -0,0 +1,1 @@\n+new\n",
        ),
        (
            "delete",
            Some("old\n"),
            "",
            FileChangeKind::Delete,
            "--- a/file.rs\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-old\n",
        ),
        (
            "move",
            Some("old\n"),
            "new\n",
            FileChangeKind::Rename,
            "--- a/file.rs\n+++ b/file.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n",
        ),
        (
            "other",
            Some("old\n"),
            "new\n",
            FileChangeKind::Modify,
            "--- a/file.rs\n+++ b/file.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n",
        ),
        (
            "edit",
            Some(
                "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11\nl12\nl13\nl14\nl15\nl16\nl17\nl18\nl19\nl20\nl21\nl22\n",
            ),
            "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nL10\nl11\nl12\nl13\nl14\nl15\nl16\nl17\nl18\nl19\nL20a\nL20b\nl21\nl22\n",
            FileChangeKind::Modify,
            concat!(
                "--- a/file.rs\n",
                "+++ b/file.rs\n",
                "@@ -7,7 +7,7 @@\n",
                " l7\n",
                " l8\n",
                " l9\n",
                "-l10\n",
                "+L10\n",
                " l11\n",
                " l12\n",
                " l13\n",
                "@@ -17,6 +17,7 @@\n",
                " l17\n",
                " l18\n",
                " l19\n",
                "-l20\n",
                "+L20a\n",
                "+L20b\n",
                " l21\n",
                " l22\n",
            ),
        ),
    ] {
        let events = state().apply_update(update(json!({
            "sessionUpdate":"tool_call", "toolCallId":"file", "title":"Change file",
            "kind":kind, "status":"completed",
            "content":[{"type":"diff","path":"file.rs","oldText":old,"newText":new}]
        })));
        let [
            AgentEvent::ItemCompleted(ThreadItem {
                content:
                    ItemContent::FileChange {
                        changes, status, ..
                    },
                ..
            }),
        ] = events.as_slice()
        else {
            panic!("{kind}: expected file item, got {events:?}");
        };
        assert_eq!(*status, ItemStatus::Completed);
        assert_eq!(
            changes,
            &[FileChange {
                path: "file.rs".into(),
                kind: operation,
                diff: Some(diff.into())
            }]
        );
    }
    for (kind, operation) in [
        ("delete", FileChangeKind::Delete),
        ("move", FileChangeKind::Rename),
        ("edit", FileChangeKind::Modify),
    ] {
        let events = state().apply_update(update(json!({
            "sessionUpdate":"tool_call", "toolCallId":"file", "title":"Change file",
            "kind":kind, "status":"completed", "locations":[{"path":"one.rs"},{"path":"two.rs"}]
        })));
        let [
            AgentEvent::ItemCompleted(ThreadItem {
                content: ItemContent::FileChange { changes, .. },
                ..
            }),
        ] = events.as_slice()
        else {
            panic!("{kind}: expected file locations, got {events:?}");
        };
        assert_eq!(
            changes,
            &[
                FileChange {
                    path: "one.rs".into(),
                    kind: operation,
                    diff: None
                },
                FileChange {
                    path: "two.rs".into(),
                    kind: operation,
                    diff: None
                },
            ]
        );
    }
    let events = state().apply_update(update(json!({
        "sessionUpdate":"tool_call", "toolCallId":"file", "title":"Opaque edit",
        "kind":"edit", "status":"completed", "rawInput":{"path":"file.rs"}, "rawOutput":"done"
    })));
    assert!(
        matches!(events.as_slice(), [AgentEvent::ItemCompleted(ThreadItem {
            content:ItemContent::ToolCall {
            image_reads: _, name, input, output:Some(output), status:ItemStatus::Completed,
            .. }, ..
        })] if name == "Opaque edit" && input == &json!({"path":"file.rs"}) && output == "done")
    );
}

#[test]
fn tool_kinds_image_reads_and_locations_map() {
    for kind in ["read", "other"] {
        let mut mapper = state();
        apply(
            &mut mapper,
            json!({"sessionUpdate":"tool_call","toolCallId":"shot","title":"Screenshot","kind":kind,"status":"in_progress"}),
        );
        let events = apply(
            &mut mapper,
            json!({"sessionUpdate":"tool_call_update","toolCallId":"shot","status":"completed","content":[
                {"type":"content","content":{"type":"text","text":"captured"}},
                {"type":"content","content":{"type":"image","mimeType":"image/png","data":"iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEElEQVR4nGNgYPiPAw0pCQCpcD/BFMrqcwAAAABJRU5ErkJggg=="}}
            ]}),
        );
        let [
            AgentEvent::ItemCompleted(ThreadItem {
                content:
                    ItemContent::ToolCall {
                        image_reads,
                        output,
                        ..
                    },
                ..
            }),
        ] = &events[..]
        else {
            panic!("tool completion: {events:?}");
        };
        assert_eq!(output.as_deref(), Some("captured"), "{kind}");
        assert_eq!(image_reads.len(), 1, "{kind}");
        assert_eq!(image_reads[0].media_type, "image/png");
    }

    let card = ItemContent::ToolCall {
        name: "Read file".into(),
        input: json!({ "path": "/repo/x.rs" }),
        output: Some("body".into()),
        status: ItemStatus::Completed,
        image_reads: Vec::new(),
        family: None,
    };
    for (kind, expected) in [
        ("read", card.clone()),
        ("other", card),
        (
            "think",
            ItemContent::Reasoning {
                text: "body".into(),
            },
        ),
    ] {
        let events = apply(
            &mut state(),
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "t1",
                "title": "Read file",
                "kind": kind,
                "status": "completed",
                "rawInput": { "path": "/repo/x.rs" },
                "content": [{ "type": "content", "content": { "type": "text", "text": "body" } }]
            }),
        );
        match events.as_slice() {
            [AgentEvent::ItemCompleted(item)] => assert_eq!(item.content, expected, "{kind}"),
            other => panic!("{kind}: expected ItemCompleted, got {other:?}"),
        }
    }

    let events = apply(
        &mut state(),
        json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "t1",
            "title": "Read file",
            "kind": "read",
            "status": "completed",
            "locations": [{ "path": "/repo/x.rs", "line": 12 }],
            "content": [{ "type": "content", "content": { "type": "text", "text": "body" } }]
        }),
    );
    let [
        AgentEvent::ItemCompleted(ThreadItem {
            content: ItemContent::ToolCall { family, .. },
            ..
        }),
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!(
        family.as_deref(),
        Some(&ToolFamily::Read {
            path: "/repo/x.rs".into(),
            first_line: Some(12),
            note: None,
        })
    );
}

#[test]
fn tool_updates_recover_missing_starts_and_preserve_status_and_input() {
    for (wire, expected) in [
        ("pending", ItemStatus::InProgress),
        ("in_progress", ItemStatus::InProgress),
        ("completed", ItemStatus::Completed),
        ("failed", ItemStatus::Failed),
    ] {
        let mut state = state();
        let events = state.apply_update(update(json!({
            "sessionUpdate":"tool_call_update", "toolCallId":"late", "title":"Late tool",
            "kind":"other", "status":"pending", "rawInput":{"path":"a.rs"}
        })));
        assert!(matches!(events.as_slice(), [AgentEvent::ItemStarted(_)]));
        let events = state.apply_update(update(json!({
            "sessionUpdate":"tool_call_update", "toolCallId":"late", "status":wire
        })));
        let item = match events.as_slice() {
            [AgentEvent::ItemUpdated(item)] if expected == ItemStatus::InProgress => item,
            [AgentEvent::ItemCompleted(item)] if expected != ItemStatus::InProgress => item,
            other => panic!("{wire}: incorrect lifecycle event {other:?}"),
        };
        assert!(
            matches!(&item.content, ItemContent::ToolCall { name, input, status, .. }
                if name == "Late tool" && input == &json!({"path":"a.rs"}) && *status == expected)
        );
    }
}

#[test]
fn plan_commands_and_usage_updates_map() {
    let mut s = state();
    s.turn = Some("turn-1".into());
    match &apply(
        &mut s,
        json!({
            "sessionUpdate": "plan",
            "entries": [
                { "content": "Read the code", "priority": "high", "status": "completed" },
                { "content": "Write the fix", "priority": "medium", "status": "in_progress" }
            ]
        }),
    )[0]
    {
        AgentEvent::PlanUpdated {
            turn_id,
            steps,
            explanation,
        } => {
            assert_eq!(turn_id.as_deref(), Some("turn-1"));
            assert!(explanation.is_none());
            assert_eq!(steps.len(), 2);
            assert_eq!(steps[0].step, "Read the code");
            assert_eq!(steps[0].status, PlanStepStatus::Completed);
            assert_eq!(steps[1].status, PlanStepStatus::InProgress);
        }
        other => panic!("expected PlanUpdated, got {other:?}"),
    }
    match &apply(
        &mut s,
        json!({
            "sessionUpdate": "available_commands_update",
            "availableCommands": [{ "name": "review", "description": "Review the diff", "input": null }]
        }),
    )[0]
    {
        AgentEvent::ProviderCommands { commands } => {
            assert_eq!(commands[0].name, "review");
            assert_eq!(commands[0].kind, ProviderCommandKind::Command);
        }
        other => panic!("expected ProviderCommands, got {other:?}"),
    }
    match &apply(
        &mut s,
        json!({ "sessionUpdate": "usage_update", "used": 1200, "size": 200000 }),
    )[0]
    {
        AgentEvent::TokenUsage(usage) => {
            assert_eq!(usage.used_tokens, Some(1200));
            assert_eq!(usage.context_window, Some(200_000));
        }
        other => panic!("expected TokenUsage, got {other:?}"),
    }
}

#[test]
fn modes_and_categorized_config_become_provider_options() {
    let mut state = state();
    let modes: acp::SessionModeState = serde_json::from_value(json!({
        "currentModeId": "build",
        "availableModes": [
            { "id": "build", "name": "Build" },
            { "id": "plan", "name": "Plan", "description": "Read-only" }
        ]
    }))
    .unwrap();
    let config: Vec<acp::SessionConfigOption> = serde_json::from_value(json!([
        { "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "sonnet", "options": [{ "value": "sonnet", "name": "Sonnet" }] },
        { "id": "thought_level", "name": "Thinking", "category": "thought_level", "type": "select", "currentValue": "medium", "options": [{ "value": "low", "name": "Low" }, { "value": "medium", "name": "Medium" }] },
        { "id": "web", "name": "Web search", "type": "boolean", "currentValue": true }
    ]))
    .unwrap();
    state.ingest_modes(Some(&modes));
    state.options.ingest(None, Some(&config));

    let AgentEvent::ProviderOptions {
        descriptors,
        selections,
    } = state.provider_options()
    else {
        unreachable!();
    };
    let ids: Vec<&str> = descriptors.iter().map(OptionDescriptor::id).collect();
    assert_eq!(
        ids,
        vec!["acp:mode", "acp:model", "reasoningEffort", "acp:cfg:web"]
    );
    assert!(matches!(
        &descriptors[3],
        OptionDescriptor::Boolean {
            default_value: true,
            ..
        }
    ));
    let selections: Vec<_> = selections
        .iter()
        .map(|selection| (selection.id.as_str(), selection.value.clone()))
        .collect();
    assert_eq!(
        selections,
        [
            ("acp:mode", json!("build")),
            ("acp:model", json!("sonnet")),
            ("reasoningEffort", json!("medium")),
            ("acp:cfg:web", json!(true)),
        ]
    );

    let events = apply(
        &mut state,
        json!({
            "sessionUpdate": "current_mode_update",
            "currentModeId": "plan"
        }),
    );
    match &events[0] {
        AgentEvent::ProviderOptions { selections, .. } => {
            assert_eq!(selections[0].value, json!("plan"));
        }
        other => panic!("expected ProviderOptions, got {other:?}"),
    }

    let events = apply(
        &mut state,
        json!({
            "sessionUpdate": "config_option_update",
            "configOptions": [
                { "id": "web", "name": "Web search", "type": "boolean", "currentValue": false }
            ]
        }),
    );
    match &events[0] {
        AgentEvent::ProviderOptions { selections, .. } => {
            let web = selections.iter().find(|s| s.id == "acp:cfg:web").unwrap();
            assert_eq!(web.value, json!(false));
        }
        other => panic!("expected ProviderOptions, got {other:?}"),
    }

    let mut fresh = State::new(ProviderKind::Acp, PathBuf::from("/workspace"));
    let model_push = json!({
        "sessionUpdate": "config_option_update",
        "configOptions": [{
            "id": "model",
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": "sonnet",
            "options": [
                { "value": "sonnet", "name": "Sonnet" },
                { "value": "opus", "name": "Opus" }
            ]
        }]
    });
    let reported = |events: Vec<AgentEvent>| {
        events.into_iter().find_map(|event| match event {
            AgentEvent::ProviderModels { models } => Some(
                models
                    .into_iter()
                    .map(|model| (model.id, model.display_name, model.is_default))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
    };
    assert_eq!(
        reported(apply(&mut fresh, model_push.clone())),
        Some(vec![
            ("sonnet".into(), "Sonnet".into(), true),
            ("opus".into(), "Opus".into(), false),
        ])
    );
    assert_eq!(reported(apply(&mut fresh, model_push)), None);
}

#[test]
fn a_mode_is_the_permission_control_of_a_provider_without_one() {
    let modes: acp::SessionModeState = serde_json::from_value(json!({
        "currentModeId": "default",
        "availableModes": [{ "id": "default", "name": "Default" }]
    }))
    .unwrap();
    let config: Vec<acp::SessionConfigOption> = serde_json::from_value(json!([{
        "id": "approvals",
        "name": "Approvals",
        "category": "mode",
        "type": "select",
        "currentValue": "ask",
        "options": [{ "value": "ask", "name": "Ask" }]
    }]))
    .unwrap();
    for (provider, expected_id, role) in [
        (
            ProviderKind::Acp,
            MODE_OPTION_ID,
            crate::OptionRole::Permission,
        ),
        (
            ProviderKind::Antigravity,
            "mode",
            crate::OptionRole::Permission,
        ),
        (
            ProviderKind::Cursor,
            MODE_OPTION_ID,
            crate::OptionRole::Model,
        ),
        (ProviderKind::Grok, MODE_OPTION_ID, crate::OptionRole::Model),
    ] {
        for (modes, config) in [(Some(&modes), None), (None, Some(config.as_slice()))] {
            let mut state = State::new(provider, PathBuf::from("/workspace"));
            state.ingest_modes(modes);
            state.options.ingest(None, config);
            let AgentEvent::ProviderOptions { descriptors, .. } = state.provider_options() else {
                unreachable!();
            };
            let [OptionDescriptor::Select { id, role: got, .. }] = descriptors.as_slice() else {
                panic!("one mode select, got {descriptors:?}");
            };
            assert_eq!((id.as_str(), *got), (expected_id, role), "{provider:?}");
        }
    }
}

#[test]
fn permission_request_carries_the_agents_own_options() {
    let recorded: Vec<Value> = include_str!("../../tests/fixtures/grok/resumed_turn.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["message"].take())
        .collect();
    let asked = recorded
        .iter()
        .position(|message| message["method"] == "session/request_permission")
        .unwrap();
    let answered = recorded[asked..]
        .iter()
        .find(|message| message["id"] == recorded[asked]["id"] && message.get("result").is_some())
        .unwrap();
    let request: acp::RequestPermissionRequest =
        serde_json::from_value(recorded[asked]["params"].clone()).unwrap();
    let approval = approval_request(
        "acp-approval-1".into(),
        Some("turn-1".into()),
        &request.tool_call,
        &request.options,
    );
    match &approval.kind {
        ApprovalKind::ExecCommand { command, .. } => {
            assert_eq!(command, "for i in 1 2 3; do echo line$i; sleep 1; done")
        }
        other => panic!("expected ExecCommand, got {other:?}"),
    }
    let options: Vec<_> = approval
        .options
        .iter()
        .map(|option| (option.id.as_str(), option.kind))
        .collect();
    assert_eq!(
        options,
        [
            ("always-allow", ApprovalOptionKind::AllowAlways),
            ("allow-once", ApprovalOptionKind::AllowOnce),
            ("reject-once", ApprovalOptionKind::RejectOnce),
            ("reject-always", ApprovalOptionKind::RejectAlways),
        ]
    );
    assert_eq!(approval.options[1].label, "Yes, proceed");
    let response = acp::RequestPermissionResponse::new(
        approval_outcome(
            &ApprovalDecision::Option("allow-once".into()),
            &approval.options,
        )
        .unwrap(),
    );
    assert_eq!(serde_json::to_value(&response).unwrap(), answered["result"]);
    assert!(matches!(
        approval_outcome(&ApprovalDecision::Cancel, &approval.options),
        Some(acp::RequestPermissionOutcome::Cancelled)
    ));
}

#[test]
fn a_file_written_for_a_call_is_that_calls_change_once() {
    let dir = TempDir::new("tcode-acp-write");
    let cwd = &dir.0;
    let path = cwd.join("notes/todo.md");
    let shown = path.to_string_lossy().into_owned();
    let call = |id: &str| {
        json!({
            "sessionUpdate":"tool_call", "toolCallId":id, "title":"Edit todo.md",
            "kind":"edit", "status":"in_progress", "locations":[{"path":path}]
        })
    };
    let changes = |event: AgentEvent| match event {
        AgentEvent::ItemUpdated(item) | AgentEvent::ItemCompleted(item) => match item.content {
            ItemContent::FileChange { changes, .. } => changes,
            other => panic!("expected a file change, got {other:?}"),
        },
        other => panic!("expected the call's item, got {other:?}"),
    };
    smol::block_on(async {
        let (client, received) = test_client(cwd.clone());
        let write = async |text: &str| {
            client
                .write_text_file(acp::WriteTextFileRequest::new("session-1", &path, text))
                .await
                .unwrap();
        };

        apply(&mut client.state.lock_recover(), call("call-1"));
        write("- buy milk\n").await;
        let created = [FileChange {
            path: shown.clone(),
            kind: FileChangeKind::Create,
            diff: Some(format!(
                "--- /dev/null\n+++ b/{shown}\n@@ -0,0 +1,1 @@\n+- buy milk\n"
            )),
        }];
        assert_eq!(changes(received.try_recv().unwrap()), created);
        let completed = apply(
            &mut client.state.lock_recover(),
            json!({
                "sessionUpdate":"tool_call_update", "toolCallId":"call-1", "status":"completed",
                "content":[{"type":"content","content":{"type":"text","text":"Created notes/todo.md"}}]
            }),
        );
        assert_eq!(changes(completed.into_iter().next().unwrap()), created);

        apply(&mut client.state.lock_recover(), call("call-2"));
        write("- buy milk\n- call Ada\n").await;
        let modified =
            format!("--- a/{shown}\n+++ b/{shown}\n@@ -1,1 +1,2 @@\n - buy milk\n+- call Ada\n");
        assert_eq!(
            changes(received.try_recv().unwrap()),
            [FileChange {
                path: shown.clone(),
                kind: FileChangeKind::Modify,
                diff: Some(modified.clone()),
            }]
        );
        let completed = apply(
            &mut client.state.lock_recover(),
            json!({
                "sessionUpdate":"tool_call_update", "toolCallId":"call-2", "status":"completed",
                "content":[{"type":"diff","path":path,"oldText":"- buy milk\n","newText":"- buy milk\n- call Ada\n"}]
            }),
        );
        assert_eq!(
            changes(completed.into_iter().next().unwrap()),
            [FileChange {
                path: shown.clone(),
                kind: FileChangeKind::Modify,
                diff: Some(modified),
            }],
            "the agent's own diff is the one account of the file"
        );
    });
}

#[test]
fn a_permission_request_ended_without_the_user_is_reported_resolved() {
    smol::block_on(async {
        let (client, received) = test_client(PathBuf::from("/workspace"));
        let request = || {
            acp::RequestPermissionRequest::new(
                "session-1",
                acp::ToolCallUpdate::new(
                    "call-1",
                    acp::ToolCallUpdateFields::new().title("Run cargo test"),
                ),
                vec![
                    acp::PermissionOption::new(
                        "allow-once",
                        "Allow",
                        acp::PermissionOptionKind::AllowOnce,
                    ),
                    acp::PermissionOption::new(
                        "reject-once",
                        "Reject",
                        acp::PermissionOptionKind::RejectOnce,
                    ),
                ],
            )
        };
        let asked = async || {
            let AgentEvent::ApprovalRequested(request) = received.recv().await.unwrap() else {
                panic!("expected ApprovalRequested")
            };
            request.id
        };

        let (answer, id) = future::zip(
            client.request_permission(request(), None, future::pending()),
            async {
                let id = asked().await;
                cancel_pending(&client.state, &client.events).await;
                id
            },
        )
        .await;
        assert!(matches!(
            answer.unwrap().outcome,
            acp::RequestPermissionOutcome::Cancelled
        ));
        assert!(matches!(
            received.try_recv().unwrap(),
            AgentEvent::ApprovalResolved { request_id, decision: ApprovalDecision::Cancel }
                if request_id == id
        ));

        let (withdraw, withdrawal) = smol::channel::bounded::<()>(1);
        let (answer, id) = future::zip(
            client.request_permission(request(), None, async move {
                let _ = withdrawal.recv().await;
            }),
            async {
                let id = asked().await;
                withdraw.send(()).await.unwrap();
                id
            },
        )
        .await;
        assert!(answer.is_err());
        assert!(matches!(
            received.try_recv().unwrap(),
            AgentEvent::ApprovalResolved { request_id, decision: ApprovalDecision::Cancel }
                if request_id == id
        ));
    });
}

#[test]
fn approvals_classify_by_tool_kind() {
    let build = |kind: &str| {
        let tool: acp::ToolCallUpdate = serde_json::from_value(json!({
            "toolCallId": "t",
            "title": "Read config",
            "kind": kind,
            "rawInput": { "path": "a.rs" }
        }))
        .unwrap();
        approval_request("a1".into(), None, &tool, &[]).kind
    };
    assert!(matches!(build("read"), ApprovalKind::FileRead { .. }));
    assert!(matches!(build("other"), ApprovalKind::ToolUse { .. }));

    let edit: acp::ToolCallUpdate = serde_json::from_value(json!({
        "toolCallId": "t",
        "title": "Edit",
        "kind": "edit",
        "content": [{ "type": "diff", "path": "a.rs", "oldText": "a\n", "newText": "b\n" }]
    }))
    .unwrap();
    match approval_request("a2".into(), None, &edit, &[]).kind {
        ApprovalKind::FileChange { changes, .. } => assert_eq!(changes[0].path, "a.rs"),
        other => panic!("expected FileChange, got {other:?}"),
    }
}

#[test]
fn attachments_go_as_the_blocks_the_agent_takes_and_the_rest_as_paths() {
    use base64::Engine as _;
    let file = |media_type: &str, bytes: &str, path: &str| Attachment {
        media_type: media_type.into(),
        data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        source_path: Some(path.into()),
    };
    let attachments = [
        file("image/png", "png", "/up/a.png"),
        file("application/pdf", "%PDF-", "/up/b.pdf"),
        file("text/plain", "notes", "/up/my notes.txt"),
        file("audio/wav", "RIFF", "/up/c.wav"),
        file("application/zip", "PK", "/up/d.zip"),
    ];
    let capabilities = |json: serde_json::Value| -> acp::PromptCapabilities {
        serde_json::from_value(json).unwrap()
    };

    let all = capabilities(json!({ "image": true, "audio": true, "embeddedContext": true }));
    let blocks = serde_json::to_value(prompt_blocks("hello", &attachments, &all, None)).unwrap();
    assert_eq!(
        blocks,
        json!([
            { "type": "text", "text": "hello\n\n/up/d.zip" },
            { "type": "image", "mimeType": "image/png", "data": "cG5n" },
            { "type": "resource", "resource": {
                "uri": "file:///up/b.pdf", "mimeType": "application/pdf", "blob": "JVBERi0="
            } },
            { "type": "resource", "resource": {
                "uri": "file:///up/my%20notes.txt", "mimeType": "text/plain", "text": "notes"
            } },
            { "type": "audio", "mimeType": "audio/wav", "data": "UklGRg==" },
        ])
    );

    let images = capabilities(json!({ "image": true }));
    let blocks = serde_json::to_value(prompt_blocks("hello", &attachments, &images, None)).unwrap();
    assert_eq!(
        blocks,
        json!([
            { "type": "text", "text": "hello\n\n/up/b.pdf\n/up/my notes.txt\n/up/c.wav\n/up/d.zip" },
            { "type": "image", "mimeType": "image/png", "data": "cG5n" },
        ])
    );
}

#[test]
fn completed_whole_file_diffs_journal_writes_for_relayed_rewind() {
    let dir = TempDir::new("tcode-acp-journal");
    let (work, journal_dir) = (dir.0.join("work"), dir.0.join("journal"));
    std::fs::create_dir_all(&work).unwrap();

    let mut state = State::new(ProviderKind::Antigravity, work.clone());
    state.journal = Some(Arc::new(Mutex::new(WriteJournal::open(
        journal_dir.clone(),
    ))));
    state.checkpoint = Some("cp-1".into());

    let diff_call = |state: &mut State,
                     event: &str,
                     id: &str,
                     title: &str,
                     path: &Path,
                     old: Option<&str>,
                     new: &str,
                     meta: Option<Value>| {
        let mut diff = json!({ "type": "diff", "path": path, "oldText": old, "newText": new });
        if let Some(m) = meta {
            diff["_meta"] = m;
        }
        apply(
            state,
            json!({ "sessionUpdate": event, "toolCallId": id, "title": title, "kind": "edit", "status": "completed", "content": [diff] }),
        )
    };

    let edited = work.join("note.txt");
    std::fs::write(&edited, b"after\r\n").unwrap();
    let events = diff_call(
        &mut state,
        "tool_call",
        "edit-1",
        "Edit note.txt",
        &edited,
        Some("before\r\n"),
        "after\r\n",
        None,
    );
    assert!(matches!(
        events.as_slice(),
        [AgentEvent::ItemCompleted(ThreadItem {
            content: ItemContent::FileChange {
                status: ItemStatus::Completed,
                ..
            },
            ..
        })]
    ));

    let created = work.join("fresh.txt");
    std::fs::write(&created, b"brand new\n").unwrap();
    let started = apply(
        &mut state,
        json!({ "sessionUpdate": "tool_call", "toolCallId": "create-1", "title": "Write fresh.txt", "kind": "edit", "status": "in_progress" }),
    );
    assert!(matches!(started.as_slice(), [AgentEvent::ItemStarted(_)]));
    let completed = diff_call(
        &mut state,
        "tool_call_update",
        "create-1",
        "Write fresh.txt",
        &created,
        None,
        "brand new\n",
        None,
    );
    assert!(matches!(
        completed.as_slice(),
        [AgentEvent::ItemCompleted(_)]
    ));

    let hunk_file = work.join("hunk.txt");
    std::fs::write(&hunk_file, b"untouched\n").unwrap();
    let _ = diff_call(
        &mut state,
        "tool_call",
        "hunk-1",
        "Patch hunk.txt",
        &hunk_file,
        Some("old line\n"),
        "new line\n",
        Some(json!({ "old_line": 10, "new_line": 10 })),
    );

    let mismatch_file = work.join("mismatch.txt");
    std::fs::write(&mismatch_file, b"line 1\nnew fragment\nline 3\n").unwrap();
    let _ = diff_call(
        &mut state,
        "tool_call",
        "mismatch-1",
        "Fragment diff",
        &mismatch_file,
        Some("old fragment\n"),
        "new fragment\n",
        None,
    );

    let preview = WriteJournal::preview(&journal_dir, &["cp-1".into()]);
    assert_eq!(preview.files.files.len(), 2);
    assert!(preview.conflicts.is_empty());

    WriteJournal::restore(&journal_dir, &["cp-1".into()]).unwrap();
    assert_eq!(std::fs::read(&edited).unwrap(), b"before\r\n");
    assert!(!created.exists());
    assert_eq!(std::fs::read(&hunk_file).unwrap(), b"untouched\n");
    assert_eq!(
        std::fs::read(&mismatch_file).unwrap(),
        b"line 1\nnew fragment\nline 3\n"
    );
}

#[test]
fn antigravity_mode_appends_full_access_and_honors_launch_override() {
    let config: Vec<acp::SessionConfigOption> = serde_json::from_value(json!([{
        "id": "mode",
        "name": "Mode",
        "category": "mode",
        "type": "select",
        "currentValue": "default",
        "options": [
            { "value": "default", "name": "Default" },
            { "value": "auto", "name": "Auto" },
            { "value": "plan", "name": "Plan" }
        ]
    }]))
    .unwrap();

    let mut registry = OptionRegistry::new(ProviderKind::Antigravity);
    registry.ingest(None, Some(&config));
    assert_eq!(registry.value("mode"), Some(&json!("default")));
    assert!(!registry.value_requires_restart("mode", &json!("auto")));
    assert!(registry.value_requires_restart("mode", &json!("full-access")));

    let mut launched = OptionRegistry::new(ProviderKind::Antigravity);
    launched.set_launch_override("mode".into(), json!(crate::ANTIGRAVITY_FULL_ACCESS_MODE));
    launched.ingest(None, Some(&config));
    assert_eq!(launched.value("mode"), Some(&json!("full-access")));
    assert!(launched.value_requires_restart("mode", &json!("default")));

    launched.select("mode", json!("auto"));
    assert_eq!(launched.value("mode"), Some(&json!("full-access")));
}

struct WireDialect(&'static str);

impl Dialect for WireDialect {
    fn name(&self) -> &str {
        self.0
    }

    fn launch(&self, _: &SessionOptions) -> Result<Launch, AgentError> {
        unreachable!()
    }

    async fn establish(&self, setup: &Setup<'_>) -> Result<Established, AgentError> {
        let mcp_servers = setup.mcp_servers().await;
        let new = setup
            .connection
            .send_request(
                acp::NewSessionRequest::new(setup.opts.cwd.clone()).mcp_servers(mcp_servers),
            )
            .block_task()
            .await
            .map_err(|e| AgentError::Protocol(describe(&e)))?;
        setup
            .finalize_options(
                &new.session_id,
                setup.opts.model.as_deref(),
                new.modes.as_ref(),
                new.config_options,
            )
            .await;
        Ok(Established {
            resume: ResumeCursor(json!({ "acp_session_id": new.session_id.0 })),
            session_id: new.session_id,
            anew: false,
        })
    }

    fn session_update(&self, state: &mut State, n: acp::SessionNotification) -> Vec<AgentEvent> {
        state.apply_update(n.update)
    }

    fn turn_end(&self, state: &mut State, res: Result<acp::PromptResponse, sdk::Error>) -> TurnEnd {
        let (status, message) = prompt_status(&res);
        TurnEnd {
            status,
            message,
            usage: merge_prompt_usage(state, res.as_ref().ok(), true),
        }
    }

    fn owned_config_options(&self) -> &'static [&'static str] {
        &[MODEL_OPTION_ID]
    }
}

fn wire_config(model: &str, effort: &str, web_search: bool) -> Value {
    json!([
        {"id": "selected_model", "name": "Model", "category": "model", "type": "select", "currentValue": model,
         "options": [{"value": "model-a", "name": "Model A"}, {"value": "model-b", "name": "Model B"}]},
        {"id": "thought_level", "name": "Thinking Level", "category": "thought_level", "type": "select",
         "currentValue": effort, "options": [{"value": "low", "name": "Low"}, {"value": "high", "name": "High"}]},
        {"id": "web_search", "name": "Web search", "type": "boolean", "currentValue": web_search}
    ])
}

async fn run_wire_agent(mode: &'static str, mut io: smol::net::TcpStream, reqs: Sender<Value>) {
    use smol::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
    let (mut reader, mut line) = (BufReader::new(io.clone()), String::new());
    let (mut model, mut effort, mut web_search) = ("model-a".to_string(), "low".to_string(), false);
    while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
        let msg: Value = serde_json::from_str(&line).unwrap();
        line.clear();
        let method = msg["method"].as_str().unwrap_or_default();
        let _ = reqs
            .send(json!({"method": method, "params": msg["params"]}))
            .await;
        let id = msg["id"].clone();
        let reply = match method {
            "initialize" => {
                let (caps, info) = match mode {
                    "agy" => (
                        json!({}),
                        json!({"name": "Antigravity ACP Server", "version": "1.5.13"}),
                    ),
                    "http" => (
                        json!({"mcpCapabilities": {"http": true}}),
                        json!({"name": "Other", "version": "1.0"}),
                    ),
                    _ => (json!({}), json!({"name": "Other", "version": "1.0"})),
                };
                json!({"jsonrpc": "2.0", "id": id, "result": {"protocolVersion": 1, "agentCapabilities": caps, "agentInfo": info}})
            }
            "session/new" if mode == "settings" => json!({"jsonrpc": "2.0", "id": id, "result": {
                "sessionId": "s1",
                "modes": {"currentModeId": "default", "availableModes": [{"id": "default", "name": "Default"}, {"id": "auto", "name": "Auto"}]},
                "configOptions": wire_config(&model, &effort, web_search),
            }}),
            "session/new" => json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": "s1"}}),
            "session/set_config_option" => {
                let err = match (msg["params"]["configId"].as_str(), &msg["params"]["value"]) {
                    (Some("selected_model"), Value::String(v))
                        if v == "model-a" || v == "model-b" =>
                    {
                        model = v.clone();
                        None
                    }
                    (Some("thought_level"), Value::String(v)) if v == "low" || v == "high" => {
                        effort = v.clone();
                        None
                    }
                    (Some("web_search"), Value::Bool(v)) => {
                        web_search = *v;
                        None
                    }
                    _ => Some("invalid"),
                };
                match err {
                    Some(m) => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": m}})
                    }
                    None => {
                        json!({"jsonrpc": "2.0", "id": id, "result": {"configOptions": wire_config(&model, &effort, web_search)}})
                    }
                }
            }
            _ => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
        };
        io.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
        io.flush().await.unwrap();
    }
}

fn with_wire_actor(
    mode: &'static str,
    model: Option<&str>,
    option_selections: Vec<OptionSelection>,
    mcp_servers: Vec<McpRegistration>,
    f: impl AsyncFnOnce(Sender<SessionCommand>, Receiver<AgentEvent>, Receiver<Value>),
) {
    let exec = Rc::new(smol::LocalExecutor::new());
    smol::block_on(exec.run(async {
        let listener = smol::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let client_io = smol::net::TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (agent_io, _) = listener.accept().await.unwrap();
        let (reqs_tx, reqs_rx) = smol::channel::unbounded();
        let _srv = exec.spawn(run_wire_agent(mode, agent_io, reqs_tx));

        let (cmd_tx, cmd_rx) = smol::channel::unbounded();
        let (ev_tx, ev_rx) = smol::channel::unbounded();
        let (ready_tx, ready_rx) = smol::channel::bounded(1);
        let dialect = Arc::new(WireDialect(mode));
        let mut opts = SessionOptions::for_query(
            std::env::temp_dir(),
            None,
            Default::default(),
            Default::default(),
        );
        opts.model = model.map(str::to_owned);
        opts.option_selections = option_selections;
        opts.mcp_servers = mcp_servers;

        let mut init_state = State::new(ProviderKind::Acp, opts.cwd.clone());
        init_state.owned_options = dialect.owned_config_options();
        let client = Client {
            events: ev_tx.clone(),
            state: Arc::new(Mutex::new(init_state)),
            turn_tx: smol::channel::unbounded().0,
        };
        let (io_tx, io_rx) = smol::channel::bounded(1);
        let pending = Arc::new(Mutex::new(VecDeque::new()));
        let transport = sdk::ByteStreams::new(
            ObservedWriter::new(client_io.clone(), pending.clone(), ev_tx.clone()),
            client_io,
        );
        let actor_exec = exec.clone();
        let actor = exec.spawn(async move {
            let launch = Launch {
                program: PathBuf::new(),
                args: vec![],
                env: vec![],
                client_meta: None,
            };
            let tail = Default::default();
            let started = AtomicBool::new(false);
            let (_ttx, tdone) = smol::channel::unbounded();
            let _ = sdk::Client
                .v1()
                .name("wire-test")
                .connect_with(transport, async move |conn| {
                    let res = connected_actor(
                        &actor_exec,
                        ProviderKind::Acp,
                        conn,
                        &dialect,
                        &launch,
                        &opts,
                        &cmd_rx,
                        &ev_tx,
                        &ready_tx,
                        &client,
                        &tail,
                        &io_rx,
                        &_ttx,
                        &tdone,
                        &started,
                        &pending,
                    )
                    .await;
                    drop(io_tx);
                    res
                })
                .await;
        });
        ready_rx.recv().await.unwrap().unwrap();
        f(cmd_tx.clone(), ev_rx, reqs_rx).await;
        let _ = cmd_tx.send(SessionCommand::Shutdown).await;
        actor.await;
    }));
}

#[test]
fn session_new_sends_http_mcp_servers_by_capability_or_agent_info() {
    let regs = vec![
        McpRegistration {
            name: McpRegistration::SERVER_NAME_PREVIEW.into(),
            url: "http://127.0.0.1:5321/mcp".into(),
            bearer_token: "tok".into(),
        },
        McpRegistration {
            name: McpRegistration::SERVER_NAME_CONTROL.into(),
            url: "http://127.0.0.1:5322/mcp".into(),
            bearer_token: "other".into(),
        },
    ];
    let offered = json!([
        {"type": "http", "name": "tcode_preview", "url": "http://127.0.0.1:5321/mcp", "headers": [{"name": "Authorization", "value": "Bearer tok"}]},
        {"type": "http", "name": "tcode_control", "url": "http://127.0.0.1:5322/mcp", "headers": [{"name": "Authorization", "value": "Bearer other"}]}
    ]);
    for (mode, expected) in [
        ("plain", json!([])),
        ("agy", offered.clone()),
        ("http", offered),
    ] {
        with_wire_actor(
            mode,
            None,
            vec![],
            regs.clone(),
            async move |_, evs, reqs| {
                let _init = reqs.recv().await.unwrap();
                let new_req = reqs.recv().await.unwrap();
                assert_eq!(new_req["params"]["mcpServers"], expected, "mode {mode}");
                if mode == "plain" {
                    let collected: Vec<_> = std::iter::from_fn(|| evs.try_recv().ok()).collect();
                    crate::assert_any_ev!(collected, AgentEvent::McpServersNotAttached);
                }
            },
        );
    }
}

#[test]
fn establish_and_live_settings_wire_protocol() {
    use crate::test_support::ev::select;
    let opts = vec![
        select(crate::EFFORT_OPTION_ID, "high"),
        select("acp:cfg:web_search", true),
        select(crate::ACP_MODE_OPTION_ID, "auto"),
    ];
    with_wire_actor(
        "settings",
        Some("model-b"),
        opts,
        vec![],
        async |_, evs, reqs| {
            let reqs: Vec<_> = std::iter::from_fn(|| reqs.try_recv().ok()).collect();
            assert_eq!(
                reqs.iter()
                    .map(|r| (
                        r["method"].as_str().unwrap(),
                        r["params"]["configId"]
                            .as_str()
                            .or(r["params"]["modeId"].as_str())
                            .unwrap_or("")
                    ))
                    .collect::<Vec<_>>(),
                [
                    ("initialize", ""),
                    ("session/new", ""),
                    ("session/set_config_option", "selected_model"),
                    ("session/set_config_option", "thought_level"),
                    ("session/set_config_option", "web_search"),
                    ("session/set_mode", "auto"),
                ]
            );
            assert_eq!(
                (
                    &reqs[2]["params"]["value"],
                    &reqs[3]["params"]["value"],
                    &reqs[4]["params"]["value"]
                ),
                (&json!("model-b"), &json!("high"), &json!(true))
            );
            let events: Vec<_> = std::iter::from_fn(|| evs.try_recv().ok()).collect();
            crate::assert_any_ev!(events, AgentEvent::SessionStarted { model: Some(m), .. } if m == "model-b");
            let (descs, sels) = events
                .into_iter()
                .find_map(|e| match e {
                    AgentEvent::ProviderOptions {
                        descriptors,
                        selections,
                    } => Some((descriptors, selections)),
                    _ => None,
                })
                .unwrap();
            let roles: Vec<_> = descs
                .iter()
                .map(|d| match d {
                    OptionDescriptor::Select { id, role, .. }
                    | OptionDescriptor::Boolean { id, role, .. } => (id.as_str(), *role),
                })
                .collect();
            assert_eq!(
                roles,
                [
                    (crate::ACP_MODE_OPTION_ID, crate::OptionRole::Permission),
                    (crate::EFFORT_OPTION_ID, crate::OptionRole::Effort),
                    ("acp:cfg:web_search", crate::OptionRole::Model),
                ]
            );
            assert!(!sels.iter().any(|s| s.id == "acp:model"));
            assert_eq!(
                sels.iter()
                    .find(|s| s.id == crate::EFFORT_OPTION_ID)
                    .map(|s| &s.value),
                Some(&json!("high"))
            );
        },
    );

    with_wire_actor(
        "settings",
        Some("stale-model"),
        vec![select(crate::EFFORT_OPTION_ID, "high")],
        vec![],
        async |_, evs, _| {
            let events: Vec<_> = std::iter::from_fn(|| evs.try_recv().ok()).collect();
            crate::assert_any_ev!(events, AgentEvent::Warning { message } if message.contains("stale-model"));
            crate::assert_any_ev!(events, AgentEvent::SessionStarted { model: Some(m), .. } if m == "model-a");
        },
    );

    with_wire_actor("settings", None, vec![], vec![], async |cmds, evs, reqs| {
        while reqs.try_recv().is_ok() {}
        while evs.try_recv().is_ok() {}
        cmds.send(SessionCommand::ApplySettings {
            model: Some("model-b".into()),
            option_selections: vec![
                select(crate::EFFORT_OPTION_ID, "high"),
                select(crate::ACP_MODE_OPTION_ID, "auto"),
            ],
        })
        .await
        .unwrap();
        let (mut saw_model, mut applied) = (None, None);
        while applied.is_none() {
            match evs.recv().await.unwrap() {
                AgentEvent::SessionModel { model } => saw_model = Some(model),
                AgentEvent::SettingsApplied { applied: a } => applied = Some(a),
                _ => {}
            }
        }
        assert_eq!(
            (saw_model.as_deref(), applied),
            (Some("model-b"), Some(true))
        );
        let live: Vec<_> = (0..3).map(|_| reqs.try_recv().unwrap()).collect();
        assert_eq!(live[0]["params"]["value"], "model-b");
        assert_eq!(live[1]["params"]["value"], "high");
        assert_eq!(live[2]["method"], "session/set_mode");

        cmds.send(SessionCommand::ApplySettings {
            model: Some("stale-model".into()),
            option_selections: vec![],
        })
        .await
        .unwrap();
        let (mut warned, mut rejected) = (false, None);
        while rejected.is_none() {
            match evs.recv().await.unwrap() {
                AgentEvent::Warning { message } if message.contains("stale-model") => warned = true,
                AgentEvent::SettingsApplied { applied } => rejected = Some(applied),
                _ => {}
            }
        }
        assert!(warned && rejected == Some(false));
    });

    assert_eq!(
        prompt_status(&Ok(acp::PromptResponse::new(acp::StopReason::EndTurn))),
        (TurnStatus::Completed, None)
    );
    assert_eq!(
        prompt_status(&Err(sdk::Error::request_cancelled())),
        (TurnStatus::Interrupted, None)
    );
    assert_eq!(
        prompt_status(&Err(sdk::Error::invalid_params())),
        (TurnStatus::Failed, Some("Invalid params".into()))
    );
}

use super::*;
use crate::test_support::j;
use crate::{TurnStatus, assert_any_ev, assert_ev, extract_ev};

fn assistant_msg(stop_reason: &str, extra: &str) -> Value {
    let usage = r#"{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}}"#;
    j(&format!(
        r#"{{"role":"assistant","api":"openai-responses","provider":"openai","model":"gpt-test","usage":{usage},"stopReason":"{stop_reason}",{extra}}}"#
    ))
}

#[test]
fn rpc_skills_offer_the_native_command_and_expand_only_a_leading_skill_shortcut() {
    let commands = map_commands(&json!({"data":{"commands":[
        {"name":"skill:review","source":"skill","description":"Review changes"},
        {"name":"review","source":"extension"},
        {"name":"tcode-side-question","source":"extension"}
    ]}}));
    assert!(!commands.iter().any(|c| c.name == "tcode-side-question"));
    assert!(
        commands
            .iter()
            .any(|c| c.kind == ProviderCommandKind::Command
                && c.name == "skill:review"
                && !c.inline)
    );
    assert!(
        commands
            .iter()
            .any(|c| c.kind == ProviderCommandKind::Skill && c.name == "review" && !c.inline)
    );
    let wire = |text: &str| ProviderKind::Pi.native_skill_invocation(text.into(), &commands);
    assert_eq!(wire("$review the diff"), "/skill:review the diff");
    assert_eq!(wire("$review\nnext line"), "/skill:review \nnext line");
    assert_eq!(wire("see $review"), "see $review");
    assert_eq!(wire("$HOME"), "$HOME");
}

#[test]
fn responds_to_pending_extension_dialog_with_value_or_cancellation() {
    let mut approvals = HashSet::from(["confirm".to_owned()]);
    let mut dialogs = HashSet::from(["dialog".to_owned()]);
    let mut output = Vec::new();
    let dismissed = dismiss_prompts(&mut output, &mut approvals, &mut dialogs).unwrap();
    assert!(approvals.is_empty() && dialogs.is_empty());
    let responses: Vec<Value> = serde_json::Deserializer::from_slice(&output)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        responses,
        [
            j(r#"{"type":"extension_ui_response","id":"confirm","confirmed":false}"#),
            j(r#"{"type":"extension_ui_response","id":"dialog","cancelled":true}"#),
        ]
    );
    assert_ev!(
        dismissed.as_slice(),
        [
            AgentEvent::ApprovalResolved { request_id: approval, decision: ApprovalDecision::Cancel },
            AgentEvent::UserInputResolved { request_id: dialog, answers },
        ] if approval == "confirm" && dialog == "dialog" && answers.is_empty()
    );

    for (answer, response) in [
        (
            Some(json!("custom answer")),
            r#"{"type":"extension_ui_response","id":"dialog","value":"custom answer"}"#,
        ),
        (
            None,
            r#"{"type":"extension_ui_response","id":"dialog","cancelled":true}"#,
        ),
    ] {
        let mut pending = HashSet::from(["dialog".to_owned()]);
        let answers = serde_json::Map::from_iter(answer.map(|a| ("dialog".into(), a)));
        let mut output = Vec::new();
        let resolved =
            answer_dialog(&mut output, &mut pending, "dialog".into(), answers.clone()).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&output).unwrap(),
            j(response)
        );
        assert_ev!(resolved, Some(AgentEvent::UserInputResolved { request_id, answers: got }) if request_id == "dialog" && *got == answers);
        assert!(pending.is_empty());
    }
    let mut output = Vec::new();
    assert!(
        answer_dialog(
            &mut output,
            &mut HashSet::new(),
            "dialog".into(),
            serde_json::Map::new()
        )
        .unwrap()
        .is_none()
    );
    assert!(output.is_empty());
}

#[test]
fn a_notification_reaches_the_user() {
    assert_eq!(
        extension_notice(&j(r#"{"type":"extension_ui_request","id":"1","method":"notify","message":"my-extension synced 3 files"}"#)).as_deref(),
        Some("my-extension synced 3 files")
    );
    assert!(
        extension_notice(&j(r#"{"type":"extension_ui_request","id":"1","method":"setStatus","statusKey":"sync","statusText":"busy"}"#)).is_none()
    );
}

#[test]
fn maps_extension_dialog_requests_to_native_user_input() {
    let (id, select) = extension_dialog_question(&j(r#"{"type":"extension_ui_request","id":"select-id","method":"select","title":"Choose","options":["a","b"],"timeout":10000}"#)).unwrap();
    assert_eq!(
        (
            &*id,
            &*select.id,
            &*select.header,
            &*select.question,
            select.multi_select,
            &select.prefill
        ),
        ("select-id", "select-id", "pi", "Choose", false, &None)
    );
    let labels: Vec<_> = select
        .options
        .iter()
        .map(|o| (&*o.label, &*o.description))
        .collect();
    assert_eq!(labels, [("a", ""), ("b", "")]);

    let (_, input) = extension_dialog_question(&j(r#"{"type":"extension_ui_request","id":"input-id","method":"input","title":"Name","placeholder":"type here"}"#)).unwrap();
    assert_eq!(
        (&*input.question, input.options.is_empty(), &input.prefill),
        ("Name (type here)", true, &None)
    );

    let (_, editor) = extension_dialog_question(&j(r#"{"type":"extension_ui_request","id":"editor-id","method":"editor","title":"Edit","prefill":"initial text"}"#)).unwrap();
    assert_eq!(
        (
            &*editor.question,
            editor.options.is_empty(),
            editor.prefill.as_deref()
        ),
        ("Edit", true, Some("initial text"))
    );
}

#[test]
fn model_catalog_only_offers_and_defaults_to_supported_thinking_levels() {
    let disabled = j(
        r#"{"id":"test-model","provider":"test-provider","reasoning":false,"thinkingLevelMap":{"xhigh":"xhigh","max":"max"}}"#,
    );
    assert!(map_model(&disabled, None, None).unwrap().options.is_empty());

    for (mapping, expected) in [
        (None, vec!["off", "minimal", "low", "medium", "high"]),
        (
            Some(j(r#"{"low":"low"}"#)),
            vec!["off", "minimal", "low", "medium", "high"],
        ),
        (
            Some(j(
                r#"{"minimal":null,"medium":null,"xhigh":null,"max":"max"}"#,
            )),
            vec!["off", "low", "high", "max"],
        ),
        (
            Some(j(r#"{"off":null,"xhigh":"xhigh","max":null}"#)),
            vec!["minimal", "low", "medium", "high", "xhigh"],
        ),
    ] {
        let mut model = j(r#"{"id":"test-model","provider":"test-provider","reasoning":true}"#);
        if let Some(m) = mapping {
            model["thinkingLevelMap"] = m;
        }
        for selected in ["medium", "xhigh", "unsupported"] {
            let mapped = map_model(&model, None, Some(selected)).unwrap();
            let (options, default_value) = extract_ev!(&mapped.options[0], OptionDescriptor::Select { options, default_value, .. } => (options, default_value));
            let vals: Vec<_> = options.iter().map(|o| o.value.as_str()).collect();
            assert_eq!(vals, expected, "{model}");
            assert_eq!(
                default_value.as_deref(),
                expected.contains(&selected).then_some(selected)
            );
        }
    }
}

#[test]
fn displayed_custom_messages_become_work_log_items() {
    let mut mapper = PiMapper::new();
    for line in [
        r#"{"type":"message_end","message":{"role":"custom","customType":"my-extension","content":"hidden","display":false}}"#,
        r#"{"type":"message_end","message":{"role":"custom","customType":"my-extension","content":[{"type":"image","data":"ignored"}],"display":true}}"#,
    ] {
        assert!(mapper.on_message(&j(line)).is_empty());
    }

    for (line, expected) in [
        (
            r#"{"type":"message_end","message":{"role":"custom","customType":"my-extension","content":"plain text","display":true,"timestamp":1785400000000}}"#,
            "plain text",
        ),
        (
            r#"{"type":"message_end","message":{"role":"custom","customType":"my-extension","content":[{"type":"text","text":"first"},{"type":"image","data":"ignored"},{"type":"text","text":"second"}],"display":true,"timestamp":1785400000001}}"#,
            "first\nsecond",
        ),
    ] {
        let evs = mapper.on_message(&j(line));
        assert_ev!(evs.as_slice(), [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::Other { provider_kind, summary }, .. })] if provider_kind == "my-extension" && summary == expected);
    }
}

#[test]
fn a_failed_provider_request_reaches_the_user_with_its_reason() {
    let mut mapper = PiMapper::new();
    let msg = assistant_msg(
        "error",
        r#""content":[],"errorMessage":"429 rate limit reached for gpt-test","timestamp":1785400000000"#,
    );
    let mut events = Vec::new();
    for line in [
        json!({"type": "agent_start"}),
        json!({"type": "message_start", "message": msg}),
        json!({"type": "message_end", "message": msg}),
        json!({"type": "turn_end", "message": msg, "toolResults": []}),
        json!({"type": "agent_end", "messages": [msg]}),
        json!({"type": "agent_settled", "aborted": false}),
    ] {
        events.extend(mapper.on_message(&line));
    }
    assert_any_ev!(events, AgentEvent::Error { message, fatal: false } if message == "429 rate limit reached for gpt-test");
    assert_ev!(
        events.last(),
        Some(AgentEvent::TurnCompleted {
            status: TurnStatus::Failed,
            ..
        })
    );
}

#[test]
fn a_request_that_succeeds_on_retry_completes_its_turn_without_an_error() {
    let mut mapper = PiMapper::new();
    let failed = assistant_msg(
        "error",
        r#""content":[],"errorMessage":"429 rate limit reached for gpt-test","timestamp":1785400000000"#,
    );
    let answered = assistant_msg(
        "stop",
        r#""content":[{"type":"text","text":"Done."}],"timestamp":1785400002000"#,
    );
    let mut events = Vec::new();
    for line in [
        json!({"type": "agent_start"}),
        json!({"type": "message_start", "message": failed}),
        json!({"type": "message_end", "message": failed}),
        json!({"type": "turn_end", "message": failed, "toolResults": []}),
        json!({"type": "agent_end", "messages": [failed], "willRetry": true}),
        json!({"type":"auto_retry_start","attempt":1,"maxAttempts":3,"delayMs":2000,"errorMessage":"429 rate limit reached for gpt-test"}),
        json!({"type": "agent_start"}),
        json!({"type": "message_start", "message": answered}),
        json!({"type": "message_end", "message": answered}),
        json!({"type": "auto_retry_end", "success": true, "attempt": 1}),
        json!({"type": "turn_end", "message": answered, "toolResults": []}),
        json!({"type": "agent_end", "messages": [answered]}),
        json!({"type": "agent_settled", "aborted": false}),
    ] {
        events.extend(mapper.on_message(&line));
    }
    assert_any_ev!(events, AgentEvent::RequestRetry { message } if message.contains("429 rate limit reached for gpt-test"));
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
    assert_ev!(
        events.last(),
        Some(AgentEvent::TurnCompleted {
            status: TurnStatus::Completed,
            ..
        })
    );
}

fn recorded_rpc_events() -> Vec<Value> {
    include_str!("../../tests/fixtures/pi/rpc_events.jsonl")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn streamed_text(events: &[AgentEvent], kind: DeltaKind) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Delta { kind: k, text, .. } if *k == kind => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn tool_results_keep_exit_code_patch_and_images() {
    let mut mapper = PiMapper::new();
    let mut completed = Vec::new();
    mapper.on_message(&j(r#"{"type":"agent_start"}"#));
    for line in include_str!("../../tests/fixtures/pi/tool_results.jsonl").lines() {
        for ev in mapper.on_message(&j(line)) {
            if let AgentEvent::ItemCompleted(item) = ev {
                completed.push(item.content);
            }
        }
    }
    let settled = mapper.on_message(&j(r#"{"type":"agent_settled","aborted":false}"#));
    assert_ev!(
        settled.as_slice(),
        [AgentEvent::TurnCompleted {
            status: TurnStatus::Completed,
            ..
        }]
    );
    assert_eq!(
        completed,
        [
            ItemContent::CommandExecution {
                command: "echo hi; exit 3".into(),
                input: Vec::new(),
                output: "hi\n\n\nCommand exited with code 3".into(),
                exit_code: Some(3),
                status: ItemStatus::Failed,
            },
            ItemContent::FileChange {
                changes: vec![FileChange {
                    path: "a.txt".into(),
                    kind: FileChangeKind::Modify,
                    diff: Some("--- a.txt\n+++ a.txt\n@@ -1,2 +1,2 @@\n-hello\n+bye\n world\n".into()),
                }],
                status: ItemStatus::Completed,
                output: Some("Successfully replaced 1 block(s) in a.txt.".into()),
                command: None,
            },
            ItemContent::FileChange {
                changes: vec![FileChange { path: "new.txt".into(), kind: FileChangeKind::Create, diff: Some("+fresh".into()) }],
                status: ItemStatus::Completed,
                output: Some("Successfully wrote to new.txt".into()),
                command: None,
            },
            ItemContent::ToolCall {
                image_reads: vec![Attachment {
                    media_type: "image/png".into(),
                    data_base64: "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEElEQVR4nGNgYPiPAw0pCQCpcD/BFMrqcwAAAABJRU5ErkJggg==".into(),
                    source_path: None,
                }],
                name: "read".into(),
                input: j(r#"{"path":"blue.png"}"#),
                output: Some("Read image file [image/png]".into()),
                status: ItemStatus::Completed,
                family: Some(Box::new(ToolFamily::Read { path: "blue.png".into(), first_line: None, note: None })),
                workflow: None,
            },
        ]
    );
}

#[test]
fn a_read_is_the_lines_it_read_from_its_offset() {
    assert_eq!(
        tool_family(
            "read",
            &j(r#"{"path":"src/lib.rs","offset":40,"limit":2}"#),
            Some("fn main() {\n}\n\n[48 more lines in file. Use offset=42 to continue.]".into()),
            None,
            ItemStatus::Completed
        ),
        (
            Some(ToolFamily::Read {
                path: "src/lib.rs".into(),
                first_line: Some(40),
                note: Some("[48 more lines in file. Use offset=42 to continue.]".into()),
            }),
            Some("fn main() {\n}".into()),
        )
    );
}

#[cfg(unix)]
#[test]
fn a_search_is_what_it_found_under_where_it_looked() {
    let (family, _) = tool_family("grep", &j(r#"{"pattern":"TODO","path":"src"}"#), Some("a.rs-2- fn a() {\na.rs:3: // TODO: one\n\n[100 matches limit reached. Use limit=200 for more, or refine pattern]".into()), None, ItemStatus::Completed);
    assert_eq!(
        family,
        Some(ToolFamily::Search {
            scope: SearchScope::Content,
            pattern: Some("TODO".into()),
            path: Some("src".into()),
            glob: None,
            hits: Some(vec![SearchHit {
                path: "src/a.rs".into(),
                line: Some(3),
                text: Some("// TODO: one".into())
            }]),
        })
    );
    let (family, _) = tool_family(
        "ls",
        &j(r#"{"path":"src"}"#),
        Some("(empty directory)".into()),
        None,
        ItemStatus::Completed,
    );
    assert_ev!(family, Some(ToolFamily::Search { scope: SearchScope::Entries, hits: Some(hits), .. }) if hits.is_empty());
}

#[test]
fn a_tool_search_is_the_tools_it_loaded() {
    let (family, _) = tool_family(
        "tool_search",
        &j(r#"{"query":"browser"}"#),
        Some(
            "Loaded 1 tool. They are available from your next call:\n- browser_open: Open a page"
                .into(),
        ),
        Some(&j(
            r#"{"content":[],"details":{"loaded":["browser_open"]}}"#,
        )),
        ItemStatus::Completed,
    );
    assert_eq!(
        family,
        Some(ToolFamily::LoadTools {
            query: "browser".into(),
            tools: Some(vec!["browser_open".into()])
        })
    );
}

#[test]
fn maps_recorded_rpc_fixture() {
    let mut mapper = PiMapper::new();
    let events: Vec<_> = recorded_rpc_events()
        .into_iter()
        .flat_map(|m| mapper.on_message(&m))
        .collect();
    let mut streamed: Vec<(String, DeltaKind)> = Vec::new();
    for ev in &events {
        if let AgentEvent::Delta { item_id, kind, .. } = ev
            && !streamed.iter().any(|(id, _)| id == item_id)
        {
            streamed.push((item_id.clone(), *kind));
        }
    }
    let streamed_ids: Vec<&str> = streamed.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(
        streamed_ids,
        [
            "pi-assistant-1789592281572:0",
            "pi-assistant-1789592281595:0",
            "pi-assistant-1789592281595:1"
        ]
    );
    for (item_id, kind) in &streamed {
        let completed: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::ItemCompleted(i) if i.id == *item_id => Some(&i.content),
                _ => None,
            })
            .collect();
        assert_eq!(completed.len(), 1, "{item_id}");
        assert!(matches!(
            (completed[0], kind),
            (ItemContent::Reasoning { .. }, DeltaKind::ReasoningText)
                | (
                    ItemContent::AssistantMessage { .. },
                    DeltaKind::AssistantText
                )
        ));
    }
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::Reasoning { .. } | ItemContent::AssistantMessage { .. }, .. }) if !streamed_ids.contains(&id.as_str()))));
    assert_ev!(&events[0], AgentEvent::TurnStarted { .. });
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::UserMessage { text, .. }, .. }) if text == "DO NOT ECHO")));
    assert_eq!(streamed_text(&events, DeltaKind::AssistantText), "PONG");
    assert_eq!(
        streamed_text(&events, DeltaKind::ReasoningText),
        "CheckingTool done"
    );
    assert_any_ev!(events, AgentEvent::ItemUpdated(ThreadItem { content: ItemContent::CommandExecution { output, .. }, .. }) if output == "ok");
    assert_any_ev!(events, AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::CommandExecution { command, output, .. }, .. }) if command == "printf ok" && output == "ok");
    assert_any_ev!(
        events,
        AgentEvent::TokenUsage(TokenUsage {
            input_tokens: Some(12),
            output_tokens: Some(3),
            ..
        })
    );
    assert_ev!(events.last(), Some(AgentEvent::TurnCompleted { status: TurnStatus::Completed, usage: Some(TokenUsage { used_tokens: Some(27), total_processed_tokens: Some(46), cost_usd: Some(cost), .. }), .. }) if *cost == 0.75);
}

#[test]
fn a_launch_registers_tcodes_servers_and_gives_its_instructions() {
    let server = McpRegistration {
        name: McpRegistration::SERVER_NAME_CONTROL.into(),
        url: "http://127.0.0.1:4100/control".into(),
        bearer_token: "token".into(),
    };
    let files =
        LaunchFiles::write(&[server], Some("Link every pull request.\nThen stop.")).unwrap();
    let extension_path = files.extension.path().to_owned();
    let instructions_path = files.instructions.as_ref().unwrap().path().to_owned();
    let extension = std::fs::read_to_string(&extension_path).unwrap();
    let constant = |name: &str| -> Value {
        let line = extension
            .lines()
            .find_map(|l| l.strip_prefix(&format!("const {name} = ")))
            .unwrap();
        serde_json::from_str(line.strip_suffix(';').unwrap()).unwrap()
    };
    assert_eq!(
        constant("servers"),
        j(
            r#"{"tcode_control":{"url":"http://127.0.0.1:4100/control","headers":{"Authorization":"Bearer token"},"exposure":"direct"}}"#
        )
    );
    assert_eq!(constant("instructions"), json!(instructions_path));
    assert_eq!(
        std::fs::read_to_string(&instructions_path).unwrap(),
        "Link every pull request.\nThen stop."
    );
    drop(files);
    assert!(!extension_path.exists() && !instructions_path.exists());
}

#[test]
fn a_side_question_gets_its_own_answer_or_the_reason_there_is_none() {
    let request = side_question_request("tcode-7", "Why?\nIn \"short\".");
    let (command, asked) = request["message"]
        .as_str()
        .unwrap()
        .split_once(' ')
        .unwrap();
    assert_eq!(command, "/tcode-side-question");
    let asked = j(asked);
    assert_eq!(asked["id"], request["id"]);
    assert!(
        asked["prompt"]
            .as_str()
            .unwrap()
            .ends_with("\nWhy?\nIn \"short\".")
    );

    let status = |text: &str| json!({"type":"extension_ui_request","id":"1","method":"setStatus","statusKey":"tcode-side-question","statusText":text});
    for (text, expected) in [
        (
            r#"{"id":"tcode-7","text":"Because."}"#,
            Ok(Some("Because.".to_owned())),
        ),
        (r#"{"id":"tcode-7","text":""}"#, Ok(None)),
        (
            r#"{"id":"tcode-7","error":"429 rate limit reached"}"#,
            Err("429 rate limit reached".to_owned()),
        ),
    ] {
        let (id, answer) = side_answer(&status(text)).unwrap();
        assert_eq!(id, "tcode-7");
        assert_eq!(answer.map(|answer| answer.text), expected);
    }
}

#[test]
fn a_refused_request_says_when_the_limit_resets() {
    for (refusal, expected) in [
        (
            r#"{"at":1000000,"error":{"type":"usage_limit_reached","resets_at":9000}}"#,
            Some(9000),
        ),
        (
            r#"{"at":1000000,"headers":{"x-codex-primary-used-percent":"100","x-codex-primary-reset-at":"5000","x-codex-secondary-used-percent":"20","x-codex-secondary-reset-at":"8000"}}"#,
            Some(5000),
        ),
        (
            r#"{"at":1000000,"headers":{"retry-after":"7200"}}"#,
            Some(8200),
        ),
        (r#"{"at":1000000,"headers":{"retry-after":"20"}}"#, None),
    ] {
        let status = json!({"type":"extension_ui_request","id":"1","method":"setStatus","statusKey":REFUSAL_STATUS,"statusText":refusal});
        let mut mapper = PiMapper::new();
        mapper.on_message(&json!({"type":"agent_start"}));
        mapper.refusal = refusal_status(&status).unwrap();
        mapper.on_message(&json!({"type":"message_end","message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"limit"}}));
        let events = mapper.on_message(&json!({"type":"agent_end","willRetry":false}));
        assert_ev!(events.first(), Some(AgentEvent::Error { .. }));
        let reset = events.iter().find_map(|event| match event {
            AgentEvent::UsageLimitReached { resets_at } => Some(*resets_at),
            _ => None,
        });
        assert_eq!(reset, expected, "{refusal}");
    }
}

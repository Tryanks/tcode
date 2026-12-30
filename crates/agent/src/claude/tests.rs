use super::*;
use crate::test_support::{TempDir, attachment as file, ev::select, j, sample_mcp_registrations};
use crate::{
    PlanStepStatus, RunPlace, UserInputQuestion, Workflow, WorkflowPhase, assert_any_ev, assert_ev,
    extract_ev,
};

fn ctrl_ok(request_id: &str, response: Value) -> Value {
    json!({"type":"control_response","response":{"subtype":"success","request_id":request_id,"response":response}})
}

fn ctrl_err(request_id: &str, error: &str) -> Value {
    json!({"type":"control_response","response":{"subtype":"error","request_id":request_id,"error":error}})
}

fn ctrl_err_code(request_id: &str, error: &str, code: &str) -> Value {
    json!({"type":"control_response","response":{"subtype":"error","request_id":request_id,"error":error,"error_code":code}})
}

fn req_id(v: &Value) -> &str {
    v["request_id"].as_str().unwrap()
}

fn tool_use_frame(msg_id: &str, block_id: &str, name: &str, input: Value) -> String {
    json!({"type":"assistant","message":{"id":msg_id,"content":[{"type":"tool_use","id":block_id,"name":name,"input":input}]}}).to_string()
}

fn tool_result_frame(id: &str, content: Value, is_error: bool, result: Value) -> String {
    let mut frame = json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":content,"is_error":is_error}]}});
    if !result.is_null() {
        frame["tool_use_result"] = result;
    }
    frame.to_string()
}

fn feed(mapper: &mut Mapper, line: &str) -> Vec<AgentEvent> {
    mapper.on_message(j(line))
}

fn feed_all<'a>(mapper: &mut Mapper, lines: impl IntoIterator<Item = &'a str>) -> Vec<AgentEvent> {
    lines
        .into_iter()
        .flat_map(|line| feed(mapper, line))
        .collect()
}

fn feed_count(mapper: &mut Mapper, line: &str) -> Vec<AgentEvent> {
    let mut events = feed(mapper, line);
    events.retain(|e| !matches!(e, AgentEvent::BackgroundTaskList { .. }));
    events
}

#[track_caller]
fn expect_tool_family(events: &[AgentEvent]) -> &ToolFamily {
    extract_ev!(
        events,
        [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { family: Some(f), .. }, .. })] => f
    )
}

#[track_caller]
fn turn_completed_after_count(events: &[AgentEvent], count: usize) -> &AgentEvent {
    let at = events
        .iter()
        .position(|e| matches!(e, AgentEvent::TurnCompleted { .. }))
        .unwrap_or_else(|| panic!("no TurnCompleted in {events:?}"));
    assert_ev!(&events[at - 1], AgentEvent::BackgroundTasksChanged { count: p } if *p == count);
    &events[at]
}

fn settings(launch: &ClaudeLaunchOptions) -> Value {
    launch
        .settings_json
        .as_deref()
        .map(j)
        .unwrap_or(Value::Null)
}

#[test]
fn the_settings_claude_applied_are_read_back_in_tcodes_terms() {
    let answer = |sent: &str, applied: &str| {
        let mut mapper = Mapper::new();
        mapper.applied_settings =
            ClaudeLaunchOptions::resolve(Some("opus"), &[select(crate::EFFORT_OPTION_ID, sent)]);
        let read = mapper.settings_read_request();
        assert_eq!(read["request"], j(r#"{"subtype":"get_settings"}"#));
        mapper.on_message(ctrl_ok(req_id(&read), json!({"applied": j(applied)})))
    };
    let effort = |events: &[AgentEvent]| extract_ev!(events.last(), Some(AgentEvent::ProviderOptions { selections, .. }) => selections[0].value.clone());
    let events = answer(
        "ultracode",
        r#"{"model":"claude-opus-5-5[1m]","effort":"xhigh","ultracode":true}"#,
    );
    assert_ev!(events.first(), Some(AgentEvent::SessionModel { model }) if model == "opus");
    assert_eq!(effort(&events), json!("ultracode"));
    assert_eq!(
        effort(&answer(
            "ultracode",
            r#"{"effort":"xhigh","ultracode":false}"#
        )),
        json!("xhigh")
    );
    assert_eq!(effort(&answer("low", r#"{"effort":null}"#)), Value::Null);
}

#[test]
fn bash_edit_diff_is_turned_on_unless_the_users_settings_decide_it() {
    let read_with = |effective: &str| {
        let mut mapper = Mapper::new();
        let read = mapper.settings_read_request();
        mapper.on_message(ctrl_ok(req_id(&read), json!({"effective": j(effective), "sources":[], "applied":{"model":"claude-haiku-4-5","effort":null}})));
        mapper
    };
    let mut mapper = read_with(r#"{"model":"haiku"}"#);
    let [apply] = mapper.take_outgoing().try_into().expect("one request");
    assert_eq!(
        apply["request"],
        j(r#"{"subtype":"apply_flag_settings","settings":{"bashEditDiffEnabled":true}}"#)
    );
    let events = mapper.on_message(ctrl_err(req_id(&apply), "flag settings are read-only here"));
    assert_ev!(events.as_slice(), [AgentEvent::Warning { message }] if message.contains("flag settings are read-only here"));
    assert!(
        read_with(r#"{"bashEditDiffEnabled":false}"#)
            .take_outgoing()
            .is_empty()
    );
}

#[test]
fn native_permission_switches_publish_only_confirmed_values() {
    let mut mapper = Mapper::new();
    for mode in [
        "default",
        "acceptEdits",
        "auto",
        "dontAsk",
        "bypassPermissions",
    ] {
        let request = mapper.set_permission_mode_request_str(mode);
        assert_eq!(
            request["request"],
            json!({"subtype":"set_permission_mode", "mode":mode})
        );
        let events = mapper.on_message(ctrl_ok(req_id(&request), json!({})));
        assert_ev!(events.as_slice(), [AgentEvent::ProviderOptions { selections, .. }] if selections.iter().any(|s| s.id == "permissionMode" && s.value == mode));
    }
    let ask = |m: &mut Mapper| req_id(&m.set_permission_mode_request_str("auto")).to_owned();
    let id = ask(&mut mapper);
    assert_ev!(mapper.on_message(ctrl_err(&id, "unsupported mode")).as_slice(), [AgentEvent::Warning { message }] if message.contains("unsupported mode"));
    let id = ask(&mut mapper);
    assert_ev!(mapper.on_message(ctrl_ok(&id, j(r#"{"permissionMode":"dontAsk"}"#))).as_slice(), [AgentEvent::ProviderOptions { selections, .. }] if selections[0].value == "dontAsk");

    let id = ask(&mut mapper);
    let reason = "Cannot set permission mode to auto: auto mode unavailable for this model";
    let events = mapper.on_message(ctrl_err_code(&id, reason, "auto_mode_model"));
    let option_unavail = |descriptors: &[OptionDescriptor], val: &str| -> Option<Option<String>> {
        let OptionDescriptor::Select { options, .. } = &descriptors[0] else {
            return None;
        };
        options
            .iter()
            .find(|o| o.value == val)
            .map(|o| o.unavailable.clone())
    };
    assert_any_ev!(events, AgentEvent::ProviderOptions { descriptors, selections } if selections[0].value == "dontAsk" && option_unavail(descriptors, "auto") == Some(Some(reason.into())));

    let mut auto = Mapper::new_configured("auto".into());
    let events = feed(
        &mut auto,
        r#"{"type":"system","subtype":"init","session_id":"native","permissionMode":"default"}"#,
    );
    assert_any_ev!(events, AgentEvent::ProviderOptions { descriptors, .. } if option_unavail(descriptors, "auto").flatten().is_some());
    assert_ev!(feed(&mut auto, r#"{"type":"system","subtype":"init","session_id":"native","permissionMode":"plan"}"#).as_slice(), [AgentEvent::ProviderOptions { descriptors, selections }] if selections[0].value == "plan" && option_unavail(descriptors, "plan").flatten().is_some());

    let mut supported = Mapper::new_configured("auto".into());
    feed(
        &mut supported,
        r#"{"type":"system","subtype":"init","session_id":"supported","permissionMode":"auto"}"#,
    );
    assert_ev!(feed(&mut supported, r#"{"type":"system","subtype":"init","session_id":"supported","permissionMode":"plan"}"#).as_slice(), [AgentEvent::ProviderOptions { descriptors, selections }] if selections[0].value == "plan" && option_unavail(descriptors, "plan").flatten().is_some() && option_unavail(descriptors, "auto") == Some(None));

    for confirmation in ["control_response", "init"] {
        let mut recovered = Mapper::new_configured("auto".into());
        feed(
            &mut recovered,
            r#"{"type":"system","subtype":"init","session_id":"recovered","permissionMode":"default"}"#,
        );
        let events = if confirmation == "init" {
            feed(
                &mut recovered,
                r#"{"type":"system","subtype":"init","session_id":"recovered","permissionMode":"auto"}"#,
            )
        } else {
            let id = req_id(&recovered.set_permission_mode_request_str("auto")).to_owned();
            recovered.on_message(ctrl_ok(&id, j(r#"{"permissionMode":"auto"}"#)))
        };
        assert_ev!(events.as_slice(), [AgentEvent::ProviderOptions { descriptors, selections }] if selections[0].value == "auto" && option_unavail(descriptors, "auto") == Some(None));
    }
}

#[test]
fn native_permission_requests_apply_only_the_chosen_suggestion_group() {
    let input = j(r#"{"file_path":"file.rs","content":"changed"}"#);
    let session =
        j(r#"{"type":"addRules","rules":[{"toolName":"Write"}],"destination":"session"}"#);
    let user = j(r#"{"type":"setMode","mode":"acceptEdits","destination":"userSettings"}"#);
    for choice in [
        "allow",
        "deny",
        "allow_suggestion:0",
        "allow_suggestion:1",
        "cancel",
    ] {
        let mut mapper = Mapper::new();
        let events = mapper.on_message(json!({"type":"control_request","request_id":"native","request":{"subtype":"can_use_tool","tool_name":"Write","input":input,"permission_suggestions":[session, user]}}));
        let request = extract_ev!(events.as_slice(), [AgentEvent::ApprovalRequested(r)] => r);
        assert_eq!(
            request
                .options
                .iter()
                .map(|o| o.id.as_str())
                .collect::<Vec<_>>(),
            ["allow", "deny", "allow_suggestion:0", "allow_suggestion:1"]
        );
        assert!(mapper.take_outgoing().is_empty());
        let decision = if choice == "cancel" {
            ApprovalDecision::Cancel
        } else {
            ApprovalDecision::Option(choice.into())
        };
        let body =
            &mapper.build_approval_response("native", decision).unwrap()["response"]["response"];
        if matches!(choice, "deny" | "cancel") {
            assert_eq!(
                (&body["behavior"], &body["message"]),
                (
                    &json!("deny"),
                    &json!(if choice == "cancel" {
                        "User cancelled tool execution."
                    } else {
                        "User declined tool execution."
                    })
                )
            );
        } else {
            assert_eq!(
                (&body["behavior"], &body["updatedInput"]),
                (&json!("allow"), &input)
            );
        }
        match choice {
            "allow_suggestion:0" => assert_eq!(body["updatedPermissions"], json!([session])),
            "allow_suggestion:1" => assert_eq!(body["updatedPermissions"], json!([user])),
            _ => assert!(body.get("updatedPermissions").is_none()),
        }
    }
}

#[test]
fn the_host_answers_claudes_worktree_hooks() {
    let mut mapper = Mapper::new();
    mapper.prompt_suggestions = true;
    assert_eq!(
        mapper.initialize_request(),
        j(
            r#"{"type":"control_request","request_id":"tcode-ctrl-1","request":{"subtype":"initialize","promptSuggestions":true,"hooks":{"Stop":[{"hookCallbackIds":["tcode-stop"]}],"UserPromptSubmit":[{"hookCallbackIds":["tcode-prompt"]}],"WorktreeCreate":[{"hookCallbackIds":["tcode-worktree-create"],"onFailure":"block"}],"WorktreeRemove":[{"hookCallbackIds":["tcode-worktree-remove"],"onFailure":"block"}]}}}"#
        )
    );
    feed(
        &mut mapper,
        r#"{"type":"control_request","request_id":"hook-1","request":{"subtype":"hook_callback","callback_id":"tcode-worktree-create","input":{"session_id":"native","transcript_path":"/home/me/.claude/projects/-work-repo/native.jsonl","cwd":"/work/repo","prompt_id":"prompt-1","hook_event_name":"WorktreeCreate","name":"feat"},"tool_use_id":"00000000-0000-4000-8000-000000000062"}}"#,
    );
    let answer = WorktreeAnswer::Ready {
        path: PathBuf::from("/data/worktrees/repo-1a2b3c4d/feat"),
        reused: false,
    };
    assert_eq!(
        mapper.worktree_response("hook-1", &answer),
        Some((
            j(
                r#"{"type":"control_response","response":{"subtype":"success","request_id":"hook-1","response":{"hookSpecificOutput":{"hookEventName":"WorktreeCreate","worktreePath":"/data/worktrees/repo-1a2b3c4d/feat"}}}}"#
            ),
            WorktreeRequest::Create {
                cwd: PathBuf::from("/work/repo"),
                name: "feat".into()
            }
        ))
    );
}

#[test]
fn a_subagent_works_in_the_worktree_its_hook_was_given() {
    let mut mapper = Mapper::new();
    mapper.cwd = Some(PathBuf::from("/work/repo"));
    feed(
        &mut mapper,
        r#"{"type":"assistant","message":{"id":"msg-1","role":"assistant","content":[{"type":"tool_use","id":"toolu_agent","name":"Agent","input":{"description":"Print working directory","prompt":"Run pwd","subagent_type":"general-purpose","isolation":"worktree"}}]},"parent_tool_use_id":null,"session_id":"native"}"#,
    );
    let events = feed(
        &mut mapper,
        r#"{"type":"control_request","request_id":"hook-1","request":{"subtype":"hook_callback","callback_id":"tcode-worktree-create","input":{"session_id":"native","transcript_path":"/home/me/.claude/projects/-work-repo/native.jsonl","cwd":"/work/repo","prompt_id":"prompt-1","hook_event_name":"WorktreeCreate","name":"agent-a0000000000000010"},"tool_use_id":"00000000-0000-4000-8000-000000000063"}}"#,
    );
    assert_eq!(
        events,
        [AgentEvent::WorktreeRequested {
            request_id: "hook-1".into(),
            request: WorktreeRequest::Create {
                cwd: PathBuf::from("/work/repo"),
                name: "agent-a0000000000000010".into()
            }
        }]
    );
    let worktree = PathBuf::from("/data/worktrees/repo-1a2b3c4d/agent-a0000000000000010");
    mapper
        .worktree_response(
            "hook-1",
            &WorktreeAnswer::Ready {
                path: worktree.clone(),
                reused: false,
            },
        )
        .unwrap();
    let events = feed(
        &mut mapper,
        r#"{"type":"system","subtype":"task_started","task_id":"a0000000000000010","tool_use_id":"toolu_agent","description":"Print working directory","subagent_type":"general-purpose","is_backgrounded":true,"spawn_depth":1,"task_type":"local_agent","prompt":"Run pwd","session_id":"native"}"#,
    );
    assert!(events.contains(&AgentEvent::SessionMoved {
        from: PathBuf::from("/work/repo"),
        to: worktree,
        parent_item_id: Some("toolu_agent".into())
    }));

    feed(
        &mut mapper,
        r#"{"type":"control_request","request_id":"hook-2","request":{"subtype":"hook_callback","callback_id":"tcode-worktree-remove","input":{"session_id":"native","cwd":"/work/repo","hook_event_name":"WorktreeRemove","worktree_path":"/data/worktrees/repo-1a2b3c4d/agent-a0000000000000010"}}}"#,
    );
    assert_eq!(
        mapper
            .worktree_response("hook-2", &WorktreeAnswer::Removed)
            .unwrap()
            .0,
        j(
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"hook-2","response":{}}}"#
        )
    );
    feed(
        &mut mapper,
        r#"{"type":"control_request","request_id":"hook-3","request":{"subtype":"hook_callback","callback_id":"tcode-worktree-create","input":{"session_id":"native","cwd":"/work/repo","hook_event_name":"WorktreeCreate","name":"feat"}}}"#,
    );
    let (refused, req) = mapper
        .worktree_response(
            "hook-3",
            &WorktreeAnswer::Refused {
                error: "/work/repo is not a Git repository root".into(),
            },
        )
        .unwrap();
    assert_eq!(
        refused,
        j(
            r#"{"type":"control_response","response":{"subtype":"error","request_id":"hook-3","error":"/work/repo is not a Git repository root"}}"#
        )
    );
    assert_ev!(req, WorktreeRequest::Create { name, .. } if name == "feat");
    assert!(
        mapper
            .worktree_response("hook-3", &WorktreeAnswer::Removed)
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn the_session_directory_follows_claude_in_and_out_of_worktrees() {
    let dir = TempDir::new("agent-claude-cwd");
    let checkout = dir.path().join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&checkout, &link).unwrap();
    let resolved = checkout.canonicalize().unwrap();
    let worktree = PathBuf::from("/data/worktrees/repo-1a2b3c4d/feat");
    let started = |cwd: &Path| {
        let mut mapper = Mapper::new();
        mapper.launch_cwd = Some(link.clone());
        mapper.cwd = Some(link.clone());
        mapper.worktrees = vec![worktree.clone()];
        let events = mapper.on_message(json!({"type":"system","subtype":"init","cwd":cwd,"session_id":"native","permissionMode":"default"}));
        (mapper, events)
    };
    let moved = |events: &[AgentEvent]| -> Vec<(PathBuf, PathBuf)> {
        events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::SessionMoved {
                    from,
                    to,
                    parent_item_id: None,
                } => Some((from.clone(), to.clone())),
                _ => None,
            })
            .collect()
    };

    let (mut mapper, events) = started(&resolved);
    assert_eq!(moved(&events), []);
    assert_eq!(moved(&mapper.on_message(json!({"type":"system","subtype":"init","cwd":resolved.join("src"),"session_id":"native","permissionMode":"default"}))), []);
    let run_tool = |m: &mut Mapper, id: &str, name: &str, result: Value| -> Vec<AgentEvent> {
        let frames = [
            json!({"type":"assistant","message":{"id":format!("msg-{id}"),"role":"assistant","content":[{"type":"tool_use","id":id,"name":name,"input":{}}]},"parent_tool_use_id":null,"session_id":"native"}),
            json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"done"}]},"parent_tool_use_id":null,"session_id":"native","tool_use_result":result}),
        ];
        frames.into_iter().flat_map(|f| m.on_message(f)).collect()
    };
    assert_eq!(
        moved(&run_tool(
            &mut mapper,
            "toolu_enter",
            "EnterWorktree",
            json!({"worktreePath":worktree,"message":"Created worktree. The session is now working in the worktree."})
        )),
        [(link.clone(), worktree.clone())]
    );
    assert_eq!(
        moved(&feed(
            &mut mapper,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_child_enter","content":"done"}]},"parent_tool_use_id":"toolu_agent","session_id":"native","tool_use_result":{"worktreePath":"/data/worktrees/repo-1a2b3c4d/child"}}"#
        )),
        []
    );
    assert_eq!(
        moved(&run_tool(
            &mut mapper,
            "toolu_exit",
            "ExitWorktree",
            json!({"action":"keep","originalCwd":resolved,"worktreePath":worktree,"restoredCwd":resolved,"originalCwdMissing":false})
        )),
        [(worktree.clone(), link.clone())]
    );
    assert_eq!(moved(&started(&worktree).1), [(link, worktree)]);
}

#[test]
fn a_fork_from_a_message_ends_where_its_transcript_says_it_was_sent() {
    let temp = TempDir::new("agent-claude-fork");
    let project = temp.path().join("projects/-work");
    std::fs::create_dir_all(&project).unwrap();
    let entry = |kind: &str, uuid: &str, parent: Option<&str>| {
        json!({"type":kind,"uuid":uuid,"parentUuid":parent,"sessionId":"source","message":{"role":kind,"content":[{"type":"text","text":"text"}]}}).to_string()
    };
    std::fs::write(
        project.join("source.jsonl"),
        [
            entry("user", "prompt-1", None),
            entry("assistant", "reply-1", Some("prompt-1")),
            entry("user", "prompt-2", Some("reply-1")),
            entry("assistant", "reply-2", Some("prompt-2")),
            entry("user", "prompt-3", Some("reply-2")),
        ]
        .join("\n"),
    )
    .unwrap();
    let resume = Some(ResumeCursor(j(r#"{"session_id":"source"}"#)));
    assert_eq!(
        resume_args(&resume, true, None),
        ["--resume", "source", "--fork-session"]
    );
    assert_eq!(resume_args(&resume, false, None), ["--resume", "source"]);
    assert!(resume_args(&None, true, None).is_empty());

    let anchor = fork_anchor(&resume, Some(temp.path()), "prompt-2").unwrap();
    assert_eq!(
        resume_args(&resume, true, Some(&anchor)),
        [
            "--resume",
            "source",
            "--fork-session",
            "--resume-session-at",
            "reply-1"
        ]
    );
    for refused in ["prompt-1", "not-in-the-session"] {
        assert_ev!(
            fork_anchor(&resume, Some(temp.path()), refused),
            Err(AgentError::Provider(_))
        );
    }
}

#[test]
fn only_restoring_a_cut_off_turn_asks_claude_to_continue_it_with_its_own_prompt() {
    let resume = [
        "CLAUDE_CODE_RESUME_INTERRUPTED_TURN",
        "CLAUDE_CODE_RESUME_SHOWS_CUT_OFF_CALLS",
    ];
    let continuing = launch_env(true);
    let plain = launch_env(false);
    for key in resume {
        assert!(continuing.contains(&(key, "1")), "{key} missing");
        assert!(plain.iter().all(|(set, _)| *set != key), "{key} set");
    }
    assert!(
        continuing
            .iter()
            .all(|(key, _)| *key != "CLAUDE_CODE_RESUME_PROMPT")
    );
}

#[test]
fn claude_continuing_a_cut_off_turn_shows_what_it_sent_before_that_turn() {
    let mut m = Mapper::new();
    m.continuation = Some(Continuation::Asked);
    feed_all(
        &mut m,
        [
            r#"{"type":"system","subtype":"session_state_changed","state":"running","session_id":"native"}"#,
            r#"{"type":"system","subtype":"init","session_id":"native","permissionMode":"default"}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Pick the interrupted work back up."}]},"parent_tool_use_id":null,"session_id":"native","uuid":"00000000-0000-4000-8000-000000000001"}"#,
        ],
    );
    let events = feed(
        &mut m,
        r#"{"type":"assistant","message":{"id":"msg-rescue","content":[{"type":"text","text":"Carrying on."}]},"parent_tool_use_id":null,"session_id":"native","resume_reason":"interrupted_turn"}"#,
    );
    assert_ev!(
        &events[0],
        AgentEvent::ItemCompleted(ThreadItem { parent_item_id: None, content: ItemContent::UserMessage { text, .. }, .. })
            if text == "Pick the interrupted work back up."
    );
    assert_ev!(&events[1], AgentEvent::TurnStarted { .. });
    let idle = r#"{"type":"system","subtype":"session_state_changed","state":"idle","session_id":"native"}"#;
    assert!(
        !feed(&mut m, idle)
            .iter()
            .any(|event| matches!(event, AgentEvent::ContinuationDeclined))
    );
}

#[test]
fn claude_with_nothing_to_continue_declines_once_it_has_answered_the_launch() {
    let answer_settings = |m: &mut Mapper| {
        let request = m.settings_read_request();
        let answer = json!({"type":"control_response","response":{"subtype":"success","request_id":request["request_id"],"response":{}}});
        let events = feed(m, &answer.to_string());
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::ContinuationDeclined))
    };
    let mut silent = Mapper::new();
    silent.continuation = Some(Continuation::Asked);
    assert!(answer_settings(&mut silent));

    let mut going_on = Mapper::new();
    going_on.continuation = Some(Continuation::Asked);
    feed(
        &mut going_on,
        r#"{"type":"system","subtype":"session_state_changed","state":"running","session_id":"native"}"#,
    );
    assert!(!answer_settings(&mut going_on));
    assert_ev!(
        feed(
            &mut going_on,
            r#"{"type":"system","subtype":"session_state_changed","state":"idle","session_id":"native"}"#
        )
        .as_slice(),
        [AgentEvent::ContinuationDeclined]
    );
}

#[test]
fn a_launch_passes_the_selected_mode_and_leaves_the_users_arguments_last() {
    let os = |args: &[&str]| -> Vec<std::ffi::OsString> { args.iter().map(Into::into).collect() };
    let launch = ClaudeLaunchOptions {
        model_id: Some("claude-opus-4-8".into()),
        effort: Some("high".into()),
        settings_json: Some(r#"{"fastMode":true}"#.into()),
        ..ClaudeLaunchOptions::default()
    };
    let mcp = [crate::McpRegistration {
        name: "tcode_pull_requests".into(),
        url: "http://127.0.0.1:1/mcp".into(),
        bearer_token: "token".into(),
    }];
    let mcp_config = mcp_args(&mcp);
    let expected = os(&[
        "--print",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--permission-prompt-tool",
        "stdio",
        "--permission-mode",
        "auto",
        "--allow-dangerously-skip-permissions",
        "--replay-user-messages",
        "--include-hook-events",
        "--model",
        "claude-opus-4-8",
        "--effort",
        "high",
        "--settings",
        r#"{"fastMode":true}"#,
        "--resume",
        "native",
        &mcp_config[0],
        &mcp_config[1],
        "--append-system-prompt-file",
        "/tmp/instructions.md",
        "--permission-mode",
        "plan",
    ]);
    assert_eq!(
        launch_args(
            "auto",
            &launch,
            vec!["--resume".into(), "native".into()],
            &mcp,
            Some(Path::new("/tmp/instructions.md")),
            &["--permission-mode".into(), "plan".into()]
        ),
        expected
    );
    assert_eq!(
        effective_permission_mode("default", &["--permission-mode".into(), "plan".into()]),
        "plan"
    );
    assert_eq!(
        effective_permission_mode("plan", &["--permission-mode=bypassPermissions".into()]),
        "bypassPermissions"
    );

    let regs = sample_mcp_registrations();
    for count in [0, 1, 3] {
        let args = mcp_args(&regs[..count]);
        if count == 0 {
            assert!(args.is_empty());
            continue;
        }
        assert_eq!((args.len(), args[0].as_str()), (2, "--mcp-config"));
        let servers = j(&args[1])["mcpServers"].as_object().unwrap().clone();
        assert_eq!(servers.len(), count);
        for (name, url, auth) in [
            ("tcode_preview", "http://p", "Bearer p"),
            ("tcode_control", "http://o", "Bearer o"),
            ("tcode_computer_use", "http://c", "Bearer c"),
        ]
        .into_iter()
        .take(count)
        {
            assert_eq!(
                servers[name],
                json!({"type":"http", "url":url, "headers":{"Authorization":auth}})
            );
        }
    }
}

#[test]
fn mid_stream_fallback_is_published_before_the_response_finishes() {
    let mut mapper = Mapper::new();
    mapper.start_turn();
    let (mut switched, mut completed) = (false, false);
    for line in include_str!("../../tests/fixtures/claude/mid-stream-fallback.jsonl").lines() {
        let message = j(line);
        let boundary = message
            .pointer("/message/content/0/type")
            .and_then(Value::as_str)
            == Some("fallback");
        let events = mapper.on_message(message);
        if boundary {
            assert!(
                !completed
                    && !events
                        .iter()
                        .any(|e| matches!(e, AgentEvent::TurnCompleted { .. }))
            );
            let notices: Vec<_> = events
                .iter()
                .filter(|e| matches!(e, AgentEvent::ServedModel { .. }))
                .cloned()
                .collect();
            assert_eq!(
                notices,
                [AgentEvent::ServedModel {
                    model: "claude-opus-4-8".into(),
                    from: Some("claude-fable-5".into()),
                    reason: None
                }]
            );
            switched = true;
        } else if switched {
            assert!(
                !events
                    .iter()
                    .any(|e| matches!(e, AgentEvent::ServedModel { .. }))
            );
        }
        if events
            .iter()
            .any(|e| matches!(e, AgentEvent::TurnCompleted { .. }))
        {
            assert!(switched, "the switch must be visible before completion");
            completed = true;
        }
    }
    assert!(completed);

    let mut fallback = Mapper::new();
    fallback.start_turn();
    let events = feed(
        &mut fallback,
        r#"{"type":"system","subtype":"model_refusal_fallback","trigger":"refusal","direction":"retry","scope":"session","original_model":"claude-fable-5","fallback_model":"claude-opus-4-8","request_id":"req_123","api_refusal_category":"cyber","api_refusal_explanation":null,"refused_user_message_uuid":"00000000-0000-4000-8000-000000000064","content":"Safeguards flagged this message. Switched models.","session_id":"session-1","uuid":"system-1"}"#,
    );
    assert_eq!(
        events,
        [AgentEvent::ServedModel {
            model: "claude-opus-4-8".into(),
            from: Some("claude-fable-5".into()),
            reason: Some("Safeguards flagged this message. Switched models.".into())
        }]
    );
}

#[test]
fn claude_codes_own_lines_for_the_user_are_shown_as_written() {
    let mut m = Mapper::new();
    m.start_turn();
    assert_eq!(
        feed(
            &mut m,
            r#"{"type":"system","subtype":"informational","content":"UserPromptSubmit operation blocked by hook:\n[check]: no deploys on Friday","level":"warning","prevent_continuation":true,"uuid":"system-1","session_id":"session-1"}"#
        ),
        [AgentEvent::Warning {
            message: "UserPromptSubmit operation blocked by hook:\n[check]: no deploys on Friday"
                .into()
        }]
    );
    assert_eq!(
        feed(
            &mut m,
            r#"{"type":"system","subtype":"notification","key":"error-compacting-conversation","text":"Error compacting conversation","priority":"immediate","color":"error","uuid":"system-2","session_id":"session-1"}"#
        ),
        [AgentEvent::Warning {
            message: "Error compacting conversation".into()
        }]
    );
}

#[test]
fn init_and_pushed_command_lists_preserve_skills_and_ignore_duplicate_init() {
    let mut m = Mapper::new();
    let evs = feed(
        &mut m,
        r#"{"type":"system","subtype":"init","session_id":"s1","model":"claude-opus-4-8","slash_commands":["plan","dataviz",""],"skills":["dataviz"]}"#,
    );
    assert_any_ev!(evs, AgentEvent::SessionStarted { provider_session_id, resume, model } if provider_session_id == "s1" && resume.0["session_id"] == "s1" && model.as_deref() == Some("claude-opus-4-8"));
    let cmds = |list: &[AgentEvent]| {
        list.iter()
            .find_map(|e| match e {
                AgentEvent::ProviderCommands { commands } => Some(
                    commands
                        .iter()
                        .map(|c| (c.name.clone(), c.description.clone(), c.kind, c.inline))
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(
        cmds(&evs),
        [
            ("plan".into(), None, ProviderCommandKind::Command, false),
            ("dataviz".into(), None, ProviderCommandKind::Command, true),
            ("dataviz".into(), None, ProviderCommandKind::Skill, true)
        ]
    );
    let repeated = feed(
        &mut m,
        r#"{"type":"system","subtype":"init","session_id":"s1","model":"claude-opus-4-8"}"#,
    );
    assert!(!repeated.iter().any(|e| matches!(
        e,
        AgentEvent::SessionStarted { .. } | AgentEvent::ProviderCommands { .. }
    )));
    let events = feed(
        &mut m,
        r#"{"type":"system","subtype":"commands_changed","commands":[{"name":"plan","description":"Plan the work","argumentHint":""},{"name":"dataviz","description":"Draw a chart","argumentHint":""},{"name":"deploy","description":"","argumentHint":"<env>","aliases":["ops:deploy"]}],"uuid":"system-1","session_id":"s1"}"#,
    );
    assert_eq!(
        cmds(&events),
        [
            (
                "plan".into(),
                Some("Plan the work".into()),
                ProviderCommandKind::Command,
                false
            ),
            (
                "dataviz".into(),
                Some("Draw a chart".into()),
                ProviderCommandKind::Command,
                true
            ),
            ("deploy".into(), None, ProviderCommandKind::Command, false),
            (
                "dataviz".into(),
                Some("Draw a chart".into()),
                ProviderCommandKind::Skill,
                true
            )
        ]
    );
}

#[test]
fn classifier_refusal_and_stop_reason_warning_dedup() {
    let mut m = Mapper::new();
    m.start_turn();
    assert_any_ev!(
        feed(
            &mut m,
            r#"{"type":"assistant","message":{"id":"msg-refusal","model":"<synthetic>","stop_reason":"refusal","stop_details":{"type":"refusal","category":"cyber","explanation":"This request triggered cyber content restrictions."},"content":[{"type":"text","text":"API Error: safeguards flagged this message. Details: `[cyber]`"}]},"parent_tool_use_id":null}"#
        ),
        AgentEvent::Warning { .. }
    );
    let events = feed(
        &mut m,
        r#"{"type":"result","subtype":"success","is_error":true,"stop_reason":"refusal","result":"API Error: safeguards flagged this message. Details: `[cyber]`","terminal_reason":"api_error","modelUsage":{"claude-fable-5":{"inputTokens":1,"outputTokens":0}}}"#,
    );
    assert_any_ev!(events, AgentEvent::Error { fatal: false, message } if message.contains("[cyber]"));
    assert_any_ev!(
        events,
        AgentEvent::TurnCompleted {
            status: TurnStatus::Failed,
            ..
        }
    );

    let mut dedup = Mapper::new();
    assert_ev!(feed(&mut dedup, r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"refusal"}}}"#).as_slice(), [AgentEvent::Warning { .. }]);
    assert!(
        feed(
            &mut dedup,
            r#"{"type":"assistant","message":{"id":"msg-1","stop_reason":"refusal","content":[]}}"#
        )
        .is_empty()
    );
}

#[test]
fn replayed_user_message_exposes_native_turn_checkpoint() {
    let mut m = Mapper::new();
    let turn_id = m.start_turn();
    assert_ev!(feed(&mut m, r#"{"type":"user","uuid":"checkpoint-1","message":{"content":[{"type":"text","text":"hello"}]}}"#).as_slice(), [AgentEvent::TurnCheckpoint { turn_id: t, checkpoint_id }] if t == &turn_id && checkpoint_id == "checkpoint-1");
}

#[test]
fn a_side_question_is_answered_beside_the_running_turn_and_stays_out_of_it() {
    let mut m = Mapper::new();
    m.start_turn();
    let (reply, answer) = smol::channel::bounded(1);
    let asked = m.ask_side_question("What is the secret word?".into(), reply);
    assert_eq!(
        asked["request"],
        j(r#"{"subtype":"side_question","question":"What is the secret word?"}"#)
    );
    let progress = format!(
        r#"{{"type":"system","subtype":"control_request_progress","request_id":"{}","status":"started","uuid":"u-1","session_id":"s1"}}"#,
        req_id(&asked)
    );
    assert!(feed(&mut m, &progress).is_empty());
    assert!(
        m.on_message(ctrl_ok(
            req_id(&asked),
            j(r#"{"response":"PELICAN","synthetic":false}"#)
        ))
        .is_empty()
    );
    assert_eq!(
        answer.try_recv().unwrap(),
        Ok(crate::SideAnswer {
            text: Some("PELICAN".into()),
            instructions: None,
        })
    );

    let (reply, answer) = smol::channel::bounded(1);
    let asked = m.ask_side_question("Anything?".into(), reply);
    let error = "Unsupported control request subtype: side_question";
    m.on_message(ctrl_err_code(req_id(&asked), error, "unsupported_request"));
    assert_eq!(answer.try_recv().unwrap(), Err(error.to_owned()));
}

#[test]
fn rewind_preview_interruption_and_files_fallback_behave_as_expected() {
    let mut m = Mapper::new();
    assert_eq!(
        m.begin_preview("checkpoint-2".into(), RewindMode::FilesAndConversation),
        Some(j(
            r#"{"type":"control_request","request_id":"tcode-ctrl-1","request":{"subtype":"rewind_files","user_message_id":"checkpoint-2","dry_run":true}}"#
        ))
    );
    assert_eq!(
        m.begin_preview("checkpoint-2".into(), RewindMode::Conversation),
        None
    );

    m.start_turn();
    let interrupt = m.begin_rewind(
        "checkpoint-2".into(),
        RewindMode::FilesAndConversation,
        Some("checkpoint-4".into()),
    );
    assert_eq!(interrupt["request"], j(r#"{"subtype":"interrupt"}"#));
    assert!(
        m.on_message(ctrl_ok(req_id(&interrupt), json!({})))
            .is_empty()
    );
    let files = m.take_outgoing().remove(0);
    assert_eq!(
        files["request"],
        j(r#"{"subtype":"rewind_files","user_message_id":"checkpoint-2"}"#)
    );
    let error = "Failed to rewind: No file checkpoint found for this message.";
    assert!(m.on_message(ctrl_err(req_id(&files), error)).is_empty());
    let conv = m.take_outgoing().remove(0);
    assert_eq!(
        conv["request"],
        j(
            r#"{"subtype":"rewind_conversation","target_message_uuid":"checkpoint-2","last_seen_user_message_uuid":"checkpoint-4","interrupt_if_running":true,"allow_summarized_target":true}"#
        )
    );
    let events = m.on_message(ctrl_ok(
        req_id(&conv),
        j(r#"{"rewound":true,"prefillText":"original prompt"}"#),
    ));
    assert_eq!(
        serde_json::to_value(&events).unwrap(),
        j(
            r#"[{"type":"rewind_completed","checkpoint_id":"checkpoint-2","mode":"conversation","prefill":"original prompt","later_history":"truncated","incomplete":{"requested":"files_and_conversation","failure":{"reason":"nothing_to_restore","detail":"Failed to rewind: No file checkpoint found for this message."}}}]"#
        )
    );

    let mut conv = Mapper::new();
    conv.start_turn();
    conv.begin_rewind("checkpoint-2".into(), RewindMode::Conversation, None);
    let events = feed(
        &mut conv,
        r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"stopped"}"#,
    );
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
    assert_ev!(
        turn_completed_after_count(&events, 0),
        AgentEvent::TurnCompleted {
            status: TurnStatus::Interrupted,
            ..
        }
    );
}

#[test]
fn effort_map_and_context_window_launch_semantics() {
    let catalog = crate::claude_manifest::test_catalog();
    let resolve = |model: &str, sels: &[OptionSelection]| {
        ClaudeLaunchOptions::resolve_with(&catalog, Some(model), sels)
    };
    let ultra = resolve("test-wide", &[select("reasoningEffort", "ultracode")]);
    assert_eq!(
        (
            ultra.effort.as_deref(),
            settings(&ultra)["ultracode"].as_bool()
        ),
        (Some("xhigh"), Some(true))
    );
    for (model, effort, expected) in [
        ("test-narrow", Some("max"), Some("high")),
        ("test-wide", Some("max"), Some("max")),
        ("test-fixed", Some("xhigh"), Some("max")),
        ("test-wide", Some("bogus"), Some("medium")),
        ("test-wide", None, Some("medium")),
        ("test-plain", Some("low"), None),
        ("test-unknown", Some("high"), None),
    ] {
        let sels: Vec<_> = effort
            .map(|e| select("reasoningEffort", e))
            .into_iter()
            .collect();
        assert_eq!(
            resolve(model, &sels).effort.as_deref(),
            expected,
            "{model} {effort:?}"
        );
    }

    for (model, val, expected_model, expected_compact) in [
        ("test-wide", "", "test-wide", None),
        ("test-wide", "auto", "test-wide", None),
        ("test-wide", "1m", "test-wide", Some(1_000_000)),
        ("test-wide", "200k", "test-wide", Some(200_000)),
        ("test-wide", "500000", "test-wide", Some(500_000)),
        ("test-narrow", "200k", "test-narrow", Some(200_000)),
        ("test-narrow", "", "test-narrow", Some(200_000)),
        ("test-narrow", "1m", "test-narrow[1m]", Some(1_000_000)),
        ("test-narrow", "500000", "test-narrow[1m]", Some(500_000)),
        ("test-fixed", "", "test-fixed", None),
        ("test-fixed", "auto", "test-fixed", None),
        ("test-fixed", "1m", "test-fixed", Some(1_000_000)),
        ("test-fixed", "500000", "test-fixed", Some(500_000)),
        ("WIDE", "200k", "test-wide", Some(200_000)),
        ("test-wide.0[1m]", "", "test-wide", None),
        ("test-plain", "500000", "test-plain", None),
    ] {
        let sels: Vec<_> = (!val.is_empty())
            .then(|| match val.parse::<u64>() {
                Ok(n) => select("contextWindow", n),
                Err(_) => select("contextWindow", val),
            })
            .into_iter()
            .collect();
        let launch = resolve(model, &sels);
        assert_eq!(
            (
                launch.model_id.as_deref(),
                launch
                    .settings_json
                    .as_deref()
                    .and_then(|s| j(s)["autoCompactWindow"].as_u64())
            ),
            (Some(expected_model), expected_compact),
            "{model}"
        );
    }
    for (model, expected) in [
        ("test-wide", 1_000_000),
        ("test-wide[1m]", 1_000_000),
        ("test-fixed", 1_000_000),
        ("test-plain", 200_000),
        ("test-unknown", 200_000),
    ] {
        assert_eq!(
            catalog.resolved_context_window(model, &[]),
            expected,
            "{model}"
        );
    }
}

#[test]
fn boolean_options_reach_settings_only_when_supported() {
    let catalog = crate::claude_manifest::test_catalog();
    let both = [select("fastMode", true), select("thinking", true)];
    let fixed = settings(&ClaudeLaunchOptions::resolve_with(
        &catalog,
        Some("test-fixed"),
        &both,
    ));
    assert_eq!(
        (&fixed["fastMode"], fixed.get("alwaysThinkingEnabled")),
        (&json!(true), None)
    );
    let plain = settings(&ClaudeLaunchOptions::resolve_with(
        &catalog,
        Some("test-plain"),
        &both,
    ));
    assert_eq!(
        (&plain["alwaysThinkingEnabled"], plain.get("fastMode")),
        (&json!(true), None)
    );
}

#[test]
fn todo_write_maps_to_plan_updated() {
    let mut m = Mapper::new();
    m.start_turn();
    let evs = feed(
        &mut m,
        r#"{"type":"assistant","message":{"id":"msg_t","content":[{"type":"tool_use","id":"toolu_todo","name":"TodoWrite","input":{"todos":[{"content":"Build board","status":"completed","activeForm":"Building board"},{"content":"","status":"in_progress"},{"content":"Ship","status":"todo"}]}}]}}"#,
    );
    let (turn_id, steps) = extract_ev!(evs.as_slice(), [AgentEvent::PlanUpdated { turn_id, steps, .. }] => (turn_id, steps));
    assert_eq!(
        (
            turn_id.as_deref(),
            steps.len(),
            steps[0].step.as_str(),
            steps[0].status,
            steps[1].status,
            steps[2].status
        ),
        (
            Some("turn-1"),
            3,
            "Build board",
            PlanStepStatus::Completed,
            PlanStepStatus::InProgress,
            PlanStepStatus::Pending
        )
    );
    let cleared = feed(
        &mut m,
        r#"{"type":"assistant","message":{"id":"msg_c","content":[{"type":"tool_use","id":"toolu_clear","name":"TodoWrite","input":{"todos":[]}}]}}"#,
    );
    assert_ev!(cleared.as_slice(), [AgentEvent::PlanUpdated { steps, .. }] if steps.is_empty());
}

#[test]
fn user_message_carries_images_and_documents_and_other_files_by_path() {
    let msg = user_message(
        "read these",
        &[
            file("image/png", "png", "/up/a.png"),
            file("application/pdf", "%PDF-", "/up/b.pdf"),
            file("text/plain", "notes", "/up/notes.txt"),
            file("audio/wav", "RIFF", "/up/c.wav"),
        ],
    );
    assert_eq!(
        msg["message"]["content"],
        j(
            r#"[{"type":"text","text":"read these\n\n/up/c.wav"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"cG5n"}},{"type":"document","title":"b.pdf","source":{"type":"base64","media_type":"application/pdf","data":"JVBERi0="}},{"type":"document","title":"notes.txt","source":{"type":"text","media_type":"text/plain","data":"notes"}}]"#
        )
    );
}

#[test]
fn recorded_compaction_retains_metadata_without_claiming_post_context() {
    let mut m = Mapper::new();
    let events = feed_all(
        &mut m,
        include_str!("../../tests/fixtures/claude/compaction_recorded.jsonl").lines(),
    );
    assert_eq!(events.len(), 2);
    assert_ev!(&events[0], AgentEvent::ContextCompacted(c) if c.in_progress);
    assert_ev!(&events[1], AgentEvent::ContextCompacted(c) if !c.in_progress && c.trigger.as_deref() == Some("manual") && c.pre_tokens == Some(19555) && c.post_tokens == Some(2948) && c.dropped_tokens == Some(16607) && c.duration_ms == Some(24455));
}

#[test]
fn recorded_multi_request_usage_keeps_latest_context() {
    let mut m = Mapper::new();
    m.start_turn();
    let (mut observations, mut completion) = (Vec::new(), None);
    for event in feed_all(
        &mut m,
        include_str!("../../tests/fixtures/claude/usage_recorded.jsonl").lines(),
    ) {
        match event {
            AgentEvent::TokenUsage(u) => observations.push(u.used_tokens),
            AgentEvent::TurnCompleted { usage, .. } => completion = usage,
            _ => {}
        }
    }
    assert_eq!(
        observations,
        [
            Some(20250),
            Some(20250),
            Some(20250),
            Some(20250),
            Some(20635),
            Some(20635),
            Some(20635),
            Some(20764),
            Some(20764),
            Some(20764)
        ]
    );
    let u = completion.unwrap();
    assert_eq!(
        (
            u.used_tokens,
            u.output_tokens,
            u.turn_processed_tokens,
            u.context_window
        ),
        (Some(20764), Some(5), Some(62084), Some(1000000))
    );
}

#[test]
fn result_and_streaming_usage_preserve_request_scope_and_metadata() {
    let mut m = Mapper::new();
    let turn_id = m.start_turn();
    let evs = feed(
        &mut m,
        r#"{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.125,"duration_ms":4321,"usage":{"input_tokens":100,"cache_read_input_tokens":50,"cache_creation_input_tokens":10,"output_tokens":20},"modelUsage":{"claude-opus-4-8[1m]":{"contextWindow":1000000}}}"#,
    );
    let (tid, status, u) = extract_ev!(turn_completed_after_count(&evs, 0), AgentEvent::TurnCompleted { turn_id: t, status: s, usage: Some(u) } => (t, *s, u));
    assert_eq!(
        (
            tid,
            status,
            u.input_tokens,
            u.cached_input_tokens,
            u.output_tokens,
            u.used_tokens,
            u.turn_processed_tokens,
            u.total_processed_tokens,
            u.context_window,
            u.cost_usd,
            u.duration_ms
        ),
        (
            &turn_id,
            TurnStatus::Completed,
            None,
            None,
            None,
            None,
            Some(180),
            None,
            Some(1_000_000),
            Some(0.125),
            Some(4321)
        )
    );
    m.start_turn();
    let evs = feed(
        &mut m,
        r#"{"type":"result","subtype":"success","usage":{"input_tokens":30,"output_tokens":5}}"#,
    );
    assert_ev!(turn_completed_after_count(&evs, 0), AgentEvent::TurnCompleted { usage: Some(u), .. } if u.turn_processed_tokens == Some(35) && u.total_processed_tokens.is_none());

    m.start_turn();
    assert_ev!(feed(&mut m, r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"usage-1","usage":{"input_tokens":100,"cache_read_input_tokens":400,"cache_creation_input_tokens":50,"output_tokens":0}}}}"#).last(), Some(AgentEvent::TokenUsage(u)) if u.used_tokens == Some(550));
    assert_ev!(feed(&mut m, r#"{"type":"stream_event","event":{"type":"message_delta","usage":{"output_tokens":20}}}"#).last(), Some(AgentEvent::TokenUsage(u)) if u.used_tokens == Some(550));
    let result = feed(
        &mut m,
        r#"{"type":"result","subtype":"success","usage":{"input_tokens":1000,"cache_read_input_tokens":4000000,"output_tokens":200},"modelUsage":{"claude":{"contextWindow":1000000}}}"#,
    );
    assert_any_ev!(result, AgentEvent::TurnCompleted { usage: Some(u), .. } if u.used_tokens == Some(550) && u.turn_processed_tokens == Some(4001200));
    m.start_turn();
    assert!(feed(&mut m, r#"{"type":"stream_event","event":{"type":"message_delta","usage":{"output_tokens":1}}}"#).is_empty());
    assert_ev!(feed(&mut m, r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"usage-2"}}}"#).last(), Some(AgentEvent::TokenUsage(u)) if u.used_tokens.is_none());
    assert_ev!(feed(&mut m, r#"{"type":"stream_event","event":{"type":"message_delta","usage":{"output_tokens":1}}}"#).last(), Some(AgentEvent::TokenUsage(u)) if u.used_tokens.is_none());
}

#[test]
fn rejected_rate_limit_is_emitted_after_failed_result_error() {
    let limit = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1800000000,"rateLimitType":"five_hour","utilization":1.0}}"#;
    let mut m = Mapper::new();
    feed(&mut m, limit);
    assert!(!feed(&mut m, r#"{"type":"result","subtype":"success","is_error":false,"result":"done","session_id":"sess-1"}"#).iter().any(|e| matches!(e, AgentEvent::UsageLimitReached { .. })));

    let mut m = Mapper::new();
    assert!(feed(&mut m, limit).is_empty());
    let events = feed(
        &mut m,
        r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"You've hit your limit","session_id":"sess-1"}"#,
    );
    let error_index = events
        .iter()
        .position(|e| matches!(e, AgentEvent::Error { .. }))
        .expect("failed result error");
    assert_ev!(
        events.get(error_index + 1),
        Some(AgentEvent::UsageLimitReached {
            resets_at: 1_800_000_000
        })
    );
}

#[test]
fn streamed_deltas_preserve_block_identity_and_content_kind() {
    for (index, delta, expected_kind, expected_text) in [
        (
            0,
            r#"{"type":"text_delta","text":"Hi"}"#,
            DeltaKind::AssistantText,
            "Hi",
        ),
        (
            1,
            r#"{"type":"thinking_delta","thinking":"hmm"}"#,
            DeltaKind::ReasoningText,
            "hmm",
        ),
    ] {
        let mut m = Mapper::new();
        feed(
            &mut m,
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_1"}}}"#,
        );
        let events = feed(&mut m, &json!({"type":"stream_event","event":{"type":"content_block_delta","index":index,"delta":j(delta)}}).to_string());
        assert_ev!(events.as_slice(), [AgentEvent::Delta { item_id, kind, text }] if item_id == &format!("msg_1:{index}") && *kind == expected_kind && text == expected_text);
    }
}

#[test]
fn narration_completes_its_streamed_block_as_a_summarized_message() {
    let mut m = Mapper::new();
    feed_all(
        &mut m,
        [
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"model":"claude-opus-5-5","id":"msg_n","content":[]}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}},"thinking_display":"updates"}"#,
            r#"{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_n","content":[{"type":"thinking","thinking":"","signature":"CAQS+QQKEAgTGAI4AUIIdGhpbmtpbmc"}]},"thinking_duration_ms":2214,"thinking_display":"updates"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"thinking","thinking":"","signature":""}},"thinking_display":"updates"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"thinking_delta","thinking":"f.txt contains two lines."}},"thinking_display":"updates"}"#,
        ],
    );
    let completed = feed(
        &mut m,
        r#"{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_n","content":[{"type":"thinking","thinking":"f.txt contains two lines.","signature":"CAQS0gYKEQgTGAI4AUIJbmFycmF0aW9u"}]},"narration_block_indexes":[0],"thinking_duration_ms":2,"thinking_display":"updates"}"#,
    );
    assert_ev!(completed.as_slice(), [AgentEvent::ItemCompleted(ThreadItem { id, parent_item_id: None, content: ItemContent::AssistantMessage { text, summarized: true } })] if id == "msg_n:1" && text == "f.txt contains two lines.");
}

#[test]
fn hidden_thinking_announces_itself_from_the_block_start() {
    let mut m = Mapper::new();
    feed(
        &mut m,
        r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_h"}}}"#,
    );
    assert_ev!(feed(&mut m, r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}}"#).as_slice(), [AgentEvent::ItemStarted(ThreadItem { id, parent_item_id: None, content: ItemContent::Reasoning { text } })] if id == "msg_h:0" && text.is_empty());
    for line in [
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig"}}}"#,
        r#"{"type":"assistant","message":{"id":"msg_h","content":[{"type":"thinking","thinking":"","signature":"sig"}]}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}}"#,
    ] {
        assert!(feed(&mut m, line).is_empty(), "{line}");
    }
}

#[test]
fn split_assistant_lines_keep_the_streams_block_numbering() {
    let mut m = Mapper::new();
    feed(
        &mut m,
        r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_s"}}}"#,
    );
    let streamed_id = extract_ev!(&feed(&mut m, r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Added percent_off."}}}"#)[0], AgentEvent::Delta { item_id, .. } => item_id.clone());
    assert_eq!(streamed_id, "msg_s:1");
    assert!(feed(&mut m, r#"{"type":"assistant","message":{"id":"msg_s","content":[{"type":"thinking","thinking":""}]}}"#).is_empty());
    assert_ev!(feed(&mut m, r#"{"type":"assistant","message":{"id":"msg_s","content":[{"type":"text","text":"Added percent_off."}]}}"#).as_slice(), [AgentEvent::ItemCompleted(i)] if i.id == streamed_id);
}

#[test]
fn recorded_image_read_and_subagent_tools_map_like_top_level_calls() {
    let mut mapper = Mapper::new();
    let completed: Vec<_> = feed_all(
        &mut mapper,
        include_str!("../../tests/fixtures/claude/tool_results_recorded.jsonl").lines(),
    )
    .into_iter()
    .filter_map(|e| match e {
        AgentEvent::ItemCompleted(i) => Some(i),
        _ => None,
    })
    .collect();
    let item = |id: &str| completed.iter().find(|i| i.id == id).unwrap();
    assert_ev!(&item("toolu_010000000000000000000014").content, ItemContent::ToolCall { image_reads, family: Some(f), .. } if matches!(image_reads.as_slice(), [img] if img.media_type == "image/png") && matches!(&**f, ToolFamily::Read { path, .. } if path == "blue.png"));
    let child = |id: &str| {
        let item = item(&format!("toolu_010000000000000000000015:{id}"));
        assert_eq!(
            item.parent_item_id.as_deref(),
            Some("toolu_010000000000000000000015")
        );
        &item.content
    };
    assert_ev!(child("toolu_010000000000000000000016"), ItemContent::CommandExecution { command, .. } if command == "echo hi");
    assert_eq!(
        child("toolu_010000000000000000000018"),
        &ItemContent::FileChange {
            changes: vec![FileChange { path: "/home/user/project/a.txt".into(), kind: FileChangeKind::Modify, diff: Some("-hello\n+bye".into()) }],
            status: ItemStatus::Completed,
            output: Some("The file /home/user/project/a.txt has been updated successfully. (file state is current in your context — no need to Read it back)".into()),
            command: None,
        }
    );
    assert_ev!(child("toolu_010000000000000000000017"), ItemContent::ToolCall { name, output: Some(output), family: Some(f), .. } if name == "Read" && output == "hello\nworld\n" && matches!(&**f, ToolFamily::Read { path, first_line: Some(1), .. } if path == "/home/user/project/a.txt"));
}

#[test]
fn a_command_carries_the_code_it_exited_with() {
    let mut mapper = Mapper::new();
    let started = feed(
        &mut mapper,
        &tool_use_frame(
            "msg_ps",
            "toolu_ps",
            "PowerShell",
            j(r#"{"command":"Get-ChildItem build"}"#),
        ),
    );
    assert_ev!(started.as_slice(), [AgentEvent::ItemStarted(ThreadItem { content: ItemContent::CommandExecution { command, .. }, .. })] if command == "Get-ChildItem build");
    let completed = feed(
        &mut mapper,
        &tool_result_frame(
            "toolu_ps",
            json!("Exit code 2\nGet-ChildItem: Cannot find path 'build'."),
            true,
            Value::Null,
        ),
    );
    let item = extract_ev!(completed.as_slice(), [AgentEvent::ItemCompleted(i)] => i);
    assert_eq!(
        item.content,
        ItemContent::CommandExecution {
            command: "Get-ChildItem build".into(),
            input: Vec::new(),
            output: "Get-ChildItem: Cannot find path 'build'.".into(),
            exit_code: Some(2),
            status: ItemStatus::Failed
        }
    );
}

#[test]
fn a_command_shows_its_own_result_when_its_tasks_end_is_told_first() {
    let shown = |told: &str, result: &str| {
        let mut m = Mapper::new();
        let notice = json!({"type":"system","subtype":"task_notification","task_id":"b00000004","run_id":"000000005-00000000","tool_use_id":"toolu-slow","status":told,"output_file":"","summary":"Regenerate the bindings","duration_ms":8025}).to_string();
        let told_early = feed_all(
            &mut m,
            [
                r#"{"type":"assistant","message":{"id":"msg-slow","content":[{"type":"tool_use","id":"toolu-slow","name":"Bash","input":{"command":"./regenerate.sh","description":"Regenerate the bindings"}}]}}"#,
                r#"{"type":"system","subtype":"task_started","task_id":"b00000004","run_id":"000000005-00000000","tool_use_id":"toolu-slow","description":"Regenerate the bindings","is_backgrounded":false,"task_type":"local_bash"}"#,
                notice.as_str(),
            ],
        );
        assert_ev!(told_early.as_slice(), [AgentEvent::ItemStarted(_)]);
        feed(&mut m, result)
    };

    let returned = shown(
        "failed",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"Exit code 3\nno schema","is_error":true,"tool_use_id":"toolu-slow"}]},"tool_use_result":"Error: Exit code 3\nno schema"}"#,
    );
    assert_ev!(returned.as_slice(), [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::CommandExecution { output, exit_code: Some(3), status: ItemStatus::Failed, .. }, .. })] if output == "no schema");

    let stopped = shown(
        "stopped",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"The user doesn't want to proceed with this tool use.","is_error":true,"tool_use_id":"toolu-slow"}]},"tool_use_result":"User rejected tool use"}"#,
    );
    assert_ev!(stopped.as_slice(), [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::CommandExecution { output, exit_code: None, status: ItemStatus::Interrupted, .. }, .. })] if output == "The user doesn't want to proceed with this tool use.");

    let launched = shown(
        "failed",
        r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu-slow","type":"tool_result","content":"Command running in background with ID: b00000004","is_error":false}]},"tool_use_result":{"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"b00000004"}}"#,
    );
    assert_ev!(launched.as_slice(), [AgentEvent::ItemUpdated(_), AgentEvent::ItemBackgrounded { .. }, AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::CommandExecution { output, status: ItemStatus::Failed, .. }, .. })] if output.starts_with("Command running in background"));
}

#[test]
fn a_call_the_harness_stopped_while_it_ran_is_interrupted() {
    let mut m = Mapper::new();
    let ended = feed_all(
        &mut m,
        [
            r#"{"type":"assistant","message":{"id":"msg-quick","content":[{"type":"tool_use","id":"toolu-quick","name":"Bash","input":{"command":"sleep 30","description":"Wait"}}]}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"The user doesn't want to proceed with this tool use.","is_error":true,"tool_use_id":"toolu-quick"}]},"tool_use_result":"User rejected tool use","tool_result_meta":[{"id":"toolu-quick","non_execution_kind":"user-rejected","call_ended":"stopped_during_run"}]}"#,
        ],
    );
    assert_ev!(
        ended.as_slice(),
        [
            AgentEvent::ItemStarted(_),
            AgentEvent::ItemCompleted(ThreadItem {
                content: ItemContent::CommandExecution {
                    status: ItemStatus::Interrupted,
                    ..
                },
                ..
            })
        ]
    );
}

#[test]
fn the_files_a_command_changed_follow_it_as_one_file_change() {
    let mut mapper = Mapper::new();
    feed(
        &mut mapper,
        &tool_use_frame(
            "msg_sed",
            "toolu_sed",
            "Bash",
            j(r#"{"command":"./regenerate.sh"}"#),
        ),
    );
    let completed = feed(
        &mut mapper,
        &tool_result_frame(
            "toolu_sed",
            json!(""),
            false,
            j(
                r#"{"stdout":"","stderr":"","interrupted":false,"isImage":false,"noOutputExpected":false,"bashEditDiff":{"files":[{"filePath":"/work/src/lib.rs","hunks":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":2,"lines":[" one","+two"]}]},{"filePath":"/work/new.rs","hunks":[{"oldStart":0,"oldLines":0,"newStart":1,"newLines":1,"lines":["+new"]}],"created":true},{"filePath":"/work/old.rs","hunks":[{"oldStart":1,"oldLines":1,"newStart":0,"newLines":0,"lines":["-old"]}],"deleted":true}],"moreFiles":1,"changedFiles":["/work/src/lib.rs","/work/new.rs","/work/old.rs","/work/generated.rs"]}}"#,
            ),
        ),
    );
    let (command_id, changed) = extract_ev!(completed.as_slice(), [AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::CommandExecution { .. }, .. }), AgentEvent::ItemCompleted(c)] => (id, c));
    let change = |path: &str, kind, diff: Option<&str>| FileChange {
        path: path.into(),
        kind,
        diff: diff.map(str::to_owned),
    };
    assert_eq!(
        changed.content,
        ItemContent::FileChange {
            changes: vec![
                change(
                    "/work/src/lib.rs",
                    FileChangeKind::Modify,
                    Some("@@ -1,1 +1,2 @@\n one\n+two")
                ),
                change(
                    "/work/new.rs",
                    FileChangeKind::Create,
                    Some("@@ -0,0 +1,1 @@\n+new")
                ),
                change(
                    "/work/old.rs",
                    FileChangeKind::Delete,
                    Some("@@ -1,1 +0,0 @@\n-old")
                ),
                change("/work/generated.rs", FileChangeKind::Changed, None),
            ],
            status: ItemStatus::Completed,
            output: None,
            command: Some(command_id.clone()),
        }
    );
    assert_ne!(&changed.id, command_id);
}

#[test]
fn tool_families_extract_read_search_question_web_tool_search_and_skill() {
    let mut mapper = Mapper::new();
    let started = feed_all(
        &mut mapper,
        [
            r#"{"type":"assistant","message":{"id":"msg_tools","content":[{"type":"tool_use","id":"toolu_read","name":"Read","input":{"file_path":"/work/src/lib.rs","offset":40,"limit":2}},{"type":"tool_use","id":"toolu_grep","name":"Grep","input":{"pattern":"TODO","path":"src","output_mode":"content","-C":1}},{"type":"tool_use","id":"toolu_glob","name":"Glob","input":{"pattern":"**/*.rs"}},{"type":"tool_use","id":"toolu_ask","name":"AskUserQuestion","input":{"questions":[{"question":"Which colours?","header":"Colours","multiSelect":true,"options":[{"label":"Red, green","description":"Warm and cool"},{"label":"Blue","description":"Cool"}]},{"question":"Why?","header":"Why","multiSelect":false,"options":[{"label":"Taste","description":""},{"label":"Brand","description":""}]}]}},{"type":"tool_use","id":"toolu_search","name":"WebSearch","input":{"query":"cors preflight"}},{"type":"tool_use","id":"toolu_fetch","name":"WebFetch","input":{"url":"https://example.com/cors","prompt":"How long is it cached?"}},{"type":"tool_use","id":"toolu_tools","name":"ToolSearch","input":{"query":"select:Monitor","max_results":1}},{"type":"tool_use","id":"toolu_skill","name":"Skill","input":{"skill":"pr"}}]}}"#,
        ],
    );
    let item_start = |id: &str| {
        started
            .iter()
            .find_map(|e| match e {
                AgentEvent::ItemStarted(ThreadItem {
                    id: got,
                    content:
                        ItemContent::ToolCall {
                            family: Some(f), ..
                        },
                    ..
                }) if got == id => Some(&**f),
                _ => None,
            })
            .unwrap()
    };
    assert!(
        matches!(item_start("toolu_read"), ToolFamily::Read { path, first_line: None, .. } if path == "/work/src/lib.rs")
    );
    assert_eq!(
        item_start("toolu_fetch"),
        &ToolFamily::Fetch {
            url: "https://example.com/cors".into(),
            prompt: Some("How long is it cached?".into())
        }
    );

    let mut result = |id: &str, content: Value, extra: &str| {
        feed(
            &mut mapper,
            &tool_result_frame(id, content, false, j(extra)),
        )
    };
    let read_done = result(
        "toolu_read",
        json!("40\tfn main() {\n41\t}"),
        r#"{"type":"text","file":{"filePath":"/work/src/lib.rs","content":"fn main() {\n}","numLines":2,"startLine":40,"totalLines":90}}"#,
    );
    let (output, read_f) = extract_ev!(read_done.as_slice(), [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { output, family, .. }, .. })] => (output, family));
    assert_eq!(
        (output.as_deref(), read_f.as_deref()),
        (
            Some("fn main() {\n}"),
            Some(&ToolFamily::Read {
                path: "/work/src/lib.rs".into(),
                first_line: Some(40),
                note: None
            })
        )
    );

    let grep_evs = result(
        "toolu_grep",
        json!("src/a.rs-2-fn a() {\nsrc/a.rs:3:    // TODO: one\n--\nsrc/b.rs:7:// TODO: two"),
        r#"{"mode":"content","numFiles":0,"filenames":[],"content":"src/a.rs-2-fn a() {\nsrc/a.rs:3:    // TODO: one\n--\nsrc/b.rs:7:// TODO: two","numLines":4}"#,
    );
    let hit = |path: &str, line, text: &str| SearchHit {
        path: path.into(),
        line: Some(line),
        text: Some(text.into()),
    };
    assert_eq!(
        expect_tool_family(&grep_evs),
        &ToolFamily::Search {
            scope: SearchScope::Content,
            pattern: Some("TODO".into()),
            path: Some("src".into()),
            glob: None,
            hits: Some(vec![
                hit("src/a.rs", 3, "    // TODO: one"),
                hit("src/b.rs", 7, "// TODO: two")
            ])
        }
    );

    let glob_evs = result(
        "toolu_glob",
        json!("src/a.rs\nsrc/b.rs"),
        r#"{"filenames":["src/a.rs","src/b.rs"],"durationMs":3,"numFiles":2,"truncated":false}"#,
    );
    assert_eq!(
        expect_tool_family(&glob_evs),
        &ToolFamily::Search {
            scope: SearchScope::Files,
            pattern: Some("**/*.rs".into()),
            path: None,
            glob: None,
            hits: Some(vec![
                SearchHit {
                    path: "src/a.rs".into(),
                    line: None,
                    text: None
                },
                SearchHit {
                    path: "src/b.rs".into(),
                    line: None,
                    text: None
                }
            ])
        }
    );

    let ask_evs = result(
        "toolu_ask",
        json!(
            r#"Your questions have been answered: "Which colours?"="Red, green, Blue", "Why?"="It matches the logo". You can now continue with these answers in mind."#
        ),
        r#"{"questions":[],"answers":{"Which colours?":"Red, green, Blue","Why?":"It matches the logo"}}"#,
    );
    let questions =
        extract_ev!(expect_tool_family(&ask_evs), ToolFamily::Question { questions } => questions);
    assert_eq!(
        questions
            .iter()
            .map(|q| q.answers.clone())
            .collect::<Vec<_>>(),
        [
            vec!["Red, green".to_owned(), "Blue".to_owned()],
            vec!["It matches the logo".to_owned()]
        ]
    );

    let web_evs = result(
        "toolu_search",
        json!(
            "Web search results for query: \"cors preflight\"\n\nLinks: [{\"title\":\"CORS\",\"url\":\"https://example.com/cors\"}]\n\nREMINDER: You MUST include the sources above in your response to the user using markdown hyperlinks."
        ),
        r#"{"query":"cors preflight","results":["Searching for the cache header.",{"tool_use_id":"srvtoolu_1","content":[{"title":"CORS","url":"https://example.com/cors"}]}],"durationSeconds":1.5}"#,
    );
    assert_eq!(
        expect_tool_family(&web_evs),
        &ToolFamily::WebSearch {
            query: "cors preflight".into(),
            links: Some(vec![WebLink {
                title: "CORS".into(),
                url: "https://example.com/cors".into()
            }])
        }
    );

    let paired = feed(
        &mut mapper,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_tools","content":[{"type":"tool_reference","tool_name":"Monitor"}]},{"type":"tool_result","tool_use_id":"toolu_skill","content":"Launching skill: pr"}]},"tool_use_result":{"matches":["Monitor"],"query":"select:Monitor","total_deferred_tools":12}}"#,
    );
    let families: Vec<_> = paired
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ItemCompleted(ThreadItem {
                content: ItemContent::ToolCall { family, .. },
                ..
            }) => family.as_deref().cloned(),
            _ => None,
        })
        .collect();
    assert_eq!(
        families,
        [
            ToolFamily::LoadTools {
                query: "select:Monitor".into(),
                tools: Some(vec!["Monitor".into()])
            },
            ToolFamily::Skill { name: "pr".into() }
        ]
    );
}

#[test]
fn a_resumed_sessions_stopped_task_result_leaves_the_message_turn_open() {
    let mut m = Mapper::new();
    let turn_id = m.start_turn();
    let turn_events: Vec<_> =
        include_str!("../../tests/fixtures/claude/resume_stopped_task_trace.jsonl")
            .lines()
            .flat_map(|line| feed(&mut m, line))
            .filter(|e| {
                matches!(
                    e,
                    AgentEvent::TurnStarted { .. }
                        | AgentEvent::TurnCompleted { .. }
                        | AgentEvent::ItemCompleted(ThreadItem {
                            content: ItemContent::AssistantMessage { .. },
                            ..
                        })
                )
            })
            .collect();
    assert_ev!(turn_events.as_slice(), [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::AssistantMessage { text, .. }, .. }), AgentEvent::TurnCompleted { turn_id: completed, status: TurnStatus::Completed, .. }] if text == "PONG" && completed == &turn_id);
}

#[test]
fn reinvocation_after_background_task_synthesizes_turn() {
    let mut m = Mapper::new();
    feed(
        &mut m,
        r#"{"type":"system","subtype":"init","session_id":"session-bg","model":"claude-haiku-4-5-20251001"}"#,
    );
    let first_turn_id = m.start_turn();
    assert_ev!(feed(&mut m, r#"{"type":"assistant","message":{"id":"msg-bg","content":[{"type":"tool_use","id":"toolu-bg","name":"Bash","input":{"command":"sleep 8 && echo BG_DONE","description":"Launch background sleep command","run_in_background":true}}]}}"#).as_slice(), [AgentEvent::ItemStarted(ThreadItem { content: ItemContent::CommandExecution { status: ItemStatus::InProgress, .. }, .. })]);
    assert_ev!(feed_count(&mut m, r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"bg-1","task_type":"local_bash","description":"Launch background sleep command"}]}"#).as_slice(), [AgentEvent::BackgroundTasksChanged { count: 1 }]);
    assert_ev!(feed(&mut m, r#"{"type":"system","subtype":"task_started","task_id":"bg-1","tool_use_id":"toolu-bg","description":"Launch background sleep command","task_type":"local_bash"}"#).as_slice(), [AgentEvent::BackgroundTaskList { tasks }] if tasks.len() == 1 && tasks[0].item_id.as_deref() == Some("toolu-bg") && tasks[0].kind == crate::BackgroundKind::Command);
    assert_ev!(feed(&mut m, r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu-bg","type":"tool_result","content":"Command running in background with ID: bg-1","is_error":false}]},"tool_use_result":{"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"bg-1"}}"#).as_slice(), [AgentEvent::ItemUpdated(ThreadItem { content: ItemContent::CommandExecution { status: ItemStatus::InProgress, exit_code: None, .. }, .. }), AgentEvent::ItemBackgrounded { item_id, parent_item_id: None }] if item_id == "toolu-bg");
    let first_result = feed(
        &mut m,
        r#"{"type":"result","subtype":"success","is_error":false,"result":"Background command launched."}"#,
    );
    assert_ev!(turn_completed_after_count(&first_result, 1), AgentEvent::TurnCompleted { turn_id, status: TurnStatus::Completed, .. } if turn_id == &first_turn_id);

    assert!(
        feed_count(
            &mut m,
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#
        )
        .is_empty()
    );
    assert!(feed(&mut m, r#"{"type":"system","subtype":"task_updated","task_id":"bg-1","patch":{"status":"completed","end_time":1784396058581}}"#).is_empty());
    assert_ev!(feed(&mut m, r#"{"type":"system","subtype":"task_notification","task_id":"bg-1","tool_use_id":"toolu-bg","status":"completed","output_file":"/tmp/bg-1.output","summary":"Background command completed (exit code 0)"}"#).as_slice(), [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::CommandExecution { status: ItemStatus::Completed, exit_code: Some(0), .. }, .. })]);
    assert!(!feed(&mut m, r#"{"type":"system","subtype":"init","session_id":"session-bg","model":"claude-haiku-4-5-20251001"}"#).iter().any(|e| matches!(e, AgentEvent::SessionStarted { .. } | AgentEvent::TurnStarted { .. } | AgentEvent::TurnCompleted { .. })));

    let reinvoked = feed(
        &mut m,
        r#"{"type":"assistant","message":{"id":"msg-reinvoked","content":[{"type":"text","text":"Background command completed successfully."}]}}"#,
    );
    let synth_id =
        extract_ev!(&reinvoked[0], AgentEvent::TurnStarted { turn_id } => turn_id.clone());
    assert_ne!(synth_id, first_turn_id);
    assert_ev!(&reinvoked[1], AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::AssistantMessage { text, .. }, .. }) if text == "Background command completed successfully.");

    let second_result = feed(
        &mut m,
        r#"{"type":"result","subtype":"success","is_error":false,"result":"Background command completed successfully.","origin":{"kind":"task-notification"}}"#,
    );
    assert_ev!(
        &second_result[0],
        AgentEvent::BackgroundTasksChanged { count: 0 }
    );
    assert_ev!(&second_result[1], AgentEvent::TurnCompleted { turn_id, status: TurnStatus::Completed, .. } if turn_id == &synth_id);

    let mut drain = Mapper::new();
    drain.start_turn();
    feed_count(
        &mut drain,
        r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"bg-1","task_type":"local_bash","description":"sleep"}]}"#,
    );
    turn_completed_after_count(
        &feed(
            &mut drain,
            r#"{"type":"result","subtype":"success","is_error":false}"#,
        ),
        1,
    );
    assert!(
        feed_count(
            &mut drain,
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#
        )
        .is_empty()
    );
    drain.start_turn();
    turn_completed_after_count(
        &feed(
            &mut drain,
            r#"{"type":"result","subtype":"success","is_error":false}"#,
        ),
        0,
    );
}

#[test]
fn a_live_settings_change_sends_the_model_then_the_flags() {
    let mut m = Mapper::new();
    m.applied_settings = ClaudeLaunchOptions {
        model_id: Some("claude-opus-4-8".into()),
        effort: Some("max".into()),
        ..ClaudeLaunchOptions::default()
    };
    let target = ClaudeLaunchOptions {
        model_id: Some("claude-sonnet-4-6[1m]".into()),
        effort: Some("low".into()),
        fast_mode: true,
        ..ClaudeLaunchOptions::default()
    };
    let model = m.begin_settings(target.clone()).unwrap().unwrap();
    assert_eq!(
        model["request"],
        j(r#"{"subtype":"set_model","model":"claude-sonnet-4-6[1m]"}"#)
    );
    assert!(
        m.on_message(ctrl_ok(
            req_id(&model),
            j(r#"{"model":"claude-sonnet-4-6"}"#)
        ))
        .is_empty()
    );
    let flags = m.take_outgoing().remove(0);
    assert_eq!(
        flags["request"],
        j(r#"{"subtype":"apply_flag_settings","settings":{"effortLevel":"low","fastMode":true}}"#)
    );
    assert_ev!(
        m.on_message(ctrl_ok(req_id(&flags), Value::Null))
            .as_slice(),
        [AgentEvent::SettingsApplied { applied: true }]
    );
    assert_eq!(m.begin_settings(target).unwrap(), None);
}

#[test]
fn a_live_settings_change_it_cannot_make_takes_a_restart() {
    let mut m = Mapper::new();
    m.applied_settings.model_id = Some("claude-opus-4-8".into());
    let request = m
        .begin_settings(ClaudeLaunchOptions {
            model_id: Some("claude-sonnet-4-6".into()),
            ..ClaudeLaunchOptions::default()
        })
        .unwrap()
        .unwrap();
    assert_ev!(
        m.on_message(ctrl_err_code(
            req_id(&request),
            "Unable to validate model",
            "check_failed"
        ))
        .as_slice(),
        [AgentEvent::SettingsApplied { applied: false }]
    );
    for target in [
        ClaudeLaunchOptions {
            thinking: Some(false),
            ..ClaudeLaunchOptions::default()
        },
        ClaudeLaunchOptions {
            auto_compact_window: Some(500_000),
            ..ClaudeLaunchOptions::default()
        },
    ] {
        assert!(m.begin_settings(target).is_err());
    }
    let native = ClaudeLaunchOptions {
        model_id: Some("claude-sonnet-4-6".into()),
        auto_compact_window: Some(200_000),
        native_window: true,
        ..ClaudeLaunchOptions::default()
    };
    m.applied_settings.model_id = Some("claude-opus-4-8".into());
    assert!(m.begin_settings(native.clone()).unwrap().is_some());
    let mut launched = Mapper::new();
    launched.applied_settings = native;
    assert!(
        launched
            .begin_settings(ClaudeLaunchOptions {
                model_id: Some("claude-opus-4-8".into()),
                ..ClaudeLaunchOptions::default()
            })
            .is_err()
    );
}

#[test]
fn background_tasks_are_listed_and_stopped_one_request_each() {
    let tasks = |events: &[AgentEvent]| {
        events
            .iter()
            .find_map(|e| match e {
                AgentEvent::BackgroundTaskList { tasks } => Some(tasks.clone()),
                _ => None,
            })
            .expect("task list")
    };
    let mut m = Mapper::new();
    let first = tasks(&feed(
        &mut m,
        r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a0000000000000011","run_id":"000000002-00000000","task_type":"local_agent","subagent_type":"general-purpose","description":"wait helper"}]}"#,
    ));
    assert_eq!(
        (first[0].id.as_str(), first[0].name.as_str(), first[0].kind),
        (
            "a0000000000000011",
            "wait helper",
            crate::BackgroundKind::Agent
        )
    );
    let second = tasks(&feed(
        &mut m,
        r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a0000000000000011","run_id":"000000002-00000000","task_type":"local_agent","subagent_type":"general-purpose","description":"wait helper"},{"task_id":"b00000003","run_id":"000000003-00000000","task_type":"local_bash","description":"wait","parent_task_id":"a0000000000000011"}]}"#,
    ));
    assert_eq!((second.len(), &second[0]), (2, &first[0]));
    assert_eq!(
        m.stop_task_requests(None)
            .into_iter()
            .map(|msg| msg["request"].clone())
            .collect::<Vec<_>>(),
        [
            j(r#"{"subtype":"stop_task","task_id":"a0000000000000011"}"#),
            j(r#"{"subtype":"stop_task","task_id":"b00000003"}"#)
        ]
    );
    assert_ev!(feed(&mut m, r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#).as_slice(), [AgentEvent::BackgroundTaskList { tasks }] if tasks.is_empty());
}

#[test]
fn a_call_asked_into_the_background_too_early_moves_once_it_can() {
    let mut m = Mapper::new();
    feed(
        &mut m,
        r#"{"type":"assistant","message":{"id":"msg-bash","content":[{"type":"tool_use","id":"toolu-bash","name":"Bash","input":{"command":"sleep 5","description":"Wait 5 seconds"}}]}}"#,
    );
    let refuse = |m: &mut Mapper, req: &Value| {
        m.on_message(ctrl_ok(req_id(req), j(r#"{"backgrounded":false}"#)))
    };

    let request = m.move_to_background_request("toolu-bash".into());
    assert_eq!(
        request["request"],
        j(r#"{"subtype":"background_tasks","tool_use_id":"toolu-bash"}"#)
    );
    assert!(refuse(&mut m, &request).is_empty());
    assert!(m.take_outgoing().is_empty());

    feed(
        &mut m,
        r#"{"type":"system","subtype":"task_started","task_id":"bzmuz4elk","run_id":"0mwsbmg2e-aa43feeb","tool_use_id":"toolu-bash","description":"Wait 5 seconds","is_backgrounded":false,"task_type":"local_bash","session_id":"native"}"#,
    );
    let [again] = m.take_outgoing().try_into().expect("asked again");
    assert_eq!(again["request"], request["request"]);
    assert!(refuse(&mut m, &again).is_empty() && m.take_outgoing().is_empty());

    feed(
        &mut m,
        r#"{"type":"assistant","message":{"id":"msg-quick","content":[{"type":"tool_use","id":"toolu-quick","name":"Bash","input":{"command":"true","description":"Quick"}}]}}"#,
    );
    let request = m.move_to_background_request("toolu-quick".into());
    refuse(&mut m, &request);
    feed_all(
        &mut m,
        [
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu-quick","type":"tool_result","content":"","is_error":false}]},"tool_use_result":{"stdout":"","stderr":"","interrupted":false}}"#,
            r#"{"type":"system","subtype":"task_started","task_id":"bquick","tool_use_id":"toolu-quick","description":"Quick","is_backgrounded":false,"task_type":"local_bash","session_id":"native"}"#,
        ],
    );
    assert!(m.take_outgoing().is_empty());

    let request = m.move_to_background_request("toolu-agent".into());
    assert_ev!(
        m.on_message(ctrl_err(
            req_id(&request),
            "Background tasks are disabled in this session."
        ))
        .as_slice(),
        [AgentEvent::Warning { .. }]
    );
}

#[test]
fn a_stopped_task_publishes_zero_when_the_cli_goes_idle() {
    let mut m = Mapper::new();
    feed_count(
        &mut m,
        r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b00000002","run_id":"000000004-00000000","task_type":"local_bash","description":"wait"}]}"#,
    );
    for line in [
        r#"{"type":"system","subtype":"task_updated","task_id":"b00000002","run_id":"000000004-00000000","patch":{"status":"killed","end_time":1794082805458}}"#,
        r#"{"type":"system","subtype":"task_notification","task_id":"b00000002","run_id":"000000004-00000000","tool_use_id":"toolu_0025","status":"stopped","summary":"wait"}"#,
        r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#,
    ] {
        assert!(feed_count(&mut m, line).is_empty());
    }
    let idle = r#"{"type":"system","subtype":"session_state_changed","state":"idle"}"#;
    assert_ev!(
        feed(&mut m, idle).as_slice(),
        [AgentEvent::BackgroundTasksChanged { count: 0 }]
    );
    assert!(feed(&mut m, idle).is_empty());
}

#[test]
fn non_bash_background_tasks_count_until_their_follow_up_result() {
    let mut m = Mapper::new();
    m.start_turn();
    feed(
        &mut m,
        r#"{"type":"assistant","message":{"id":"msg-spawn","content":[{"type":"tool_use","id":"toolu_agent","name":"Agent","input":{"description":"Run sleep and echo command","subagent_type":"general-purpose","run_in_background":true}}]}}"#,
    );
    assert_ev!(feed_count(&mut m, r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a0000000000000012","run_id":"000000005-00000000","task_type":"local_agent","subagent_type":"general-purpose","description":"Run sleep and echo command"}]}"#).as_slice(), [AgentEvent::BackgroundTasksChanged { count: 1 }]);
    feed_all(
        &mut m,
        [
            r#"{"type":"system","subtype":"task_started","task_id":"a0000000000000012","tool_use_id":"toolu_agent","description":"Run sleep and echo command","subagent_type":"general-purpose","is_backgrounded":true,"task_type":"local_agent"}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_agent","type":"tool_result","content":[{"type":"text","text":"Async agent launched successfully."}]}]},"tool_use_result":{"isAsync":true,"status":"async_launched","agentId":"a0000000000000012"}}"#,
        ],
    );
    turn_completed_after_count(
        &feed(
            &mut m,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"launched"}"#,
        ),
        1,
    );

    let asked = feed(
        &mut m,
        r#"{"type":"control_request","request_id":"ctrl-bg","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"cp a b"},"tool_use_id":"toolu_cp","agent_id":"a0000000000000012"}}"#,
    );
    let request = extract_ev!(asked.as_slice(), [AgentEvent::ApprovalRequested(r)] => r);
    assert_eq!(request.parent_item_id.as_deref(), Some("toolu_agent"));

    let notification = feed(
        &mut m,
        r#"{"type":"system","subtype":"task_notification","task_id":"a0000000000000012","tool_use_id":"toolu_agent","status":"completed","output_file":"/tmp/a0000000000000012.output","summary":"SUB_DONE"}"#,
    );
    assert!(
        !notification
            .iter()
            .any(|e| matches!(e, AgentEvent::ItemCompleted(_)))
    );
    assert!(
        feed_count(
            &mut m,
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#
        )
        .is_empty()
    );
    m.start_turn();
    turn_completed_after_count(
        &feed(
            &mut m,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"DONE","origin":{"kind":"task-notification","producer":"session-task","runId":"000000005-00000000"}}"#,
        ),
        0,
    );
}

#[test]
fn a_permission_request_says_why_claude_code_asks() {
    let mut m = Mapper::new();
    m.start_turn();
    let events = feed(
        &mut m,
        r#"{"type":"control_request","request_id":"ctrl-rm","request":{"subtype":"can_use_tool","tool_name":"Bash","display_name":"Bash","input":{"command":"rm -rf $F/*","description":"Clear the scratch directory"},"description":"Clear the scratch directory","decision_reason":"Dangerous rm operation detected in `rm -rf $F/*`. The target '$F/*' is a shell variable expansion: when $F is unset or empty it becomes `/`, `/*` or a top-level path. This requires explicit approval and cannot be auto-allowed by permission rules.","decision_reason_type":"safetyCheck","classifier_approvable":false,"tool_use_id":"toolu_rm"}}"#,
    );
    let request = extract_ev!(events.as_slice(), [AgentEvent::ApprovalRequested(r)] => r);
    assert_eq!(
        (
            request.reason.as_deref(),
            request.blocked_path.as_deref(),
            &request.kind
        ),
        (
            Some(
                "Dangerous rm operation detected in `rm -rf $F/*`. The target '$F/*' is a shell variable expansion: when $F is unset or empty it becomes `/`, `/*` or a top-level path. This requires explicit approval and cannot be auto-allowed by permission rules."
            ),
            None,
            &ApprovalKind::ExecCommand {
                command: "rm -rf $F/*".into(),
                cwd: None,
                description: Some("Clear the scratch directory".into())
            }
        )
    );
}

#[test]
fn approval_details_reach_native_permission_requests() {
    let mut m = Mapper::new();
    m.start_turn();
    for (tool, input, expected) in [
        (
            "Task",
            json!({"subagent_type":"explore","description":"find refs","prompt":"ignored"}),
            "explore: find refs",
        ),
        (
            "Task",
            json!({"prompt":"find references"}),
            "find references",
        ),
        ("Weird", json!({"a":1}), "Weird: {\"a\":1}"),
        (
            "Read",
            json!({"file_path":"/tmp/a.txt"}),
            "Read: {\"file_path\":\"/tmp/a.txt\"}",
        ),
    ] {
        let events = m.on_message(json!({"type":"control_request","request_id":"detail-request","request":{"subtype":"can_use_tool","tool_name":tool,"input":input}}));
        let detail =
            match &extract_ev!(events.as_slice(), [AgentEvent::ApprovalRequested(r)] => r).kind {
                ApprovalKind::ToolUse {
                    name,
                    input: actual,
                    detail,
                } if name == tool && actual == &input => detail,
                ApprovalKind::FileRead { detail } if tool == "Read" => detail,
                other => panic!("unexpected approval for {tool}: {other:?}"),
            };
        assert_eq!(detail, expected);
    }
}

#[test]
fn exit_plan_mode_shows_its_plan_and_takes_the_decision_natively() {
    let plan = "# Plan\n\n1. Write hello.txt";
    let input = json!({"plan": plan, "planFilePath": "/plans/p.md"});
    for (choice, expected) in [
        (
            ApprovalDecision::Option("allow".into()),
            json!({"behavior":"allow","updatedInput":input}),
        ),
        (
            ApprovalDecision::Option("deny".into()),
            j(r#"{"behavior":"deny","message":"User declined tool execution."}"#),
        ),
        (
            ApprovalDecision::Feedback("Use Python instead".into()),
            j(r#"{"behavior":"deny","message":"Use Python instead"}"#),
        ),
    ] {
        let mut mapper = Mapper::new();
        assert_any_ev!(mapper.on_message(json!({"type":"assistant","message":{"id":"msg_plan","content":[{"type":"tool_use","id":"toolu_plan","name":"ExitPlanMode","input":input}]}})), AgentEvent::ItemStarted(ThreadItem { id, content: ItemContent::Plan { markdown }, .. }) if id == "toolu_plan" && markdown == plan);
        let events = mapper.on_message(json!({"type":"control_request","request_id":"plan-request","request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","input":input,"tool_use_id":"toolu_plan"}}));
        let request = extract_ev!(events.as_slice(), [AgentEvent::ApprovalRequested(r)] => r);
        assert_eq!(
            request.kind,
            ApprovalKind::Plan {
                item_id: "toolu_plan".into(),
                markdown: plan.into()
            }
        );
        assert_eq!(
            request
                .options
                .iter()
                .map(|o| (o.id.as_str(), o.kind))
                .collect::<Vec<_>>(),
            [
                ("allow", ApprovalOptionKind::AllowOnce),
                ("deny", ApprovalOptionKind::RejectOnce)
            ]
        );
        assert_eq!(
            mapper
                .build_approval_response("plan-request", choice)
                .unwrap()["response"]["response"],
            expected
        );
        if expected["behavior"] == "allow" {
            assert_any_ev!(feed(&mut mapper, r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_plan","content":"User has approved your plan."}]}}"#), AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::Plan { markdown }, .. }) if id == "toolu_plan" && markdown == plan);
        }
    }

    let mut mapper = Mapper::new();
    let events = mapper.on_message(json!({"type":"control_request","request_id":"early","request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","input":{"plan":plan},"tool_use_id":"toolu_early"}}));
    assert_ev!(events.as_slice(), [AgentEvent::ItemStarted(ThreadItem { id, content: ItemContent::Plan { markdown }, .. }), AgentEvent::ApprovalRequested(ApprovalRequest { kind: ApprovalKind::Plan { item_id, .. }, .. })] if id == "toolu_early" && item_id == id && markdown == plan);
}

#[test]
fn enter_plan_mode_maps_to_plan_mode_entered_and_keeps_errors_visible() {
    let mut mapper = Mapper::new();
    assert_any_ev!(feed(&mut mapper, r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_enter_ok","name":"EnterPlanMode","input":{}}]}}"#), AgentEvent::ItemStarted(ThreadItem { id, content: ItemContent::PlanModeEntered { reason: None }, .. }) if id == "toolu_enter_ok");
    assert_any_ev!(feed(&mut mapper, r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_enter_ok","content":"Entered plan mode."}]}}"#), AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::PlanModeEntered { reason: None }, .. }) if id == "toolu_enter_ok");
    feed(
        &mut mapper,
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_enter_err","name":"EnterPlanMode","input":{}}]}}"#,
    );
    assert_any_ev!(feed(&mut mapper, r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_enter_err","is_error":true,"content":"User declined."}]}}"#), AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::ToolCall { name, status: ItemStatus::Failed | ItemStatus::Declined, output: Some(output), .. }, .. }) if id == "toolu_enter_err" && name == "EnterPlanMode" && output == "User declined.");
}

#[test]
fn prompts_claude_code_withdraws_are_reported_resolved() {
    let mut m = Mapper::new();
    m.start_turn();
    feed_all(
        &mut m,
        [
            r#"{"type":"control_request","request_id":"ctrl-bash","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"cargo test"},"tool_use_id":"toolu_bash"}}"#,
            r#"{"type":"control_request","request_id":"ctrl-ask","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which DB?","header":"DB"}]},"tool_use_id":"toolu_ask"}}"#,
        ],
    );
    assert_ev!(feed(&mut m, r#"{"type":"control_cancel_request","request_id":"ctrl-bash"}"#).as_slice(), [AgentEvent::ApprovalResolved { request_id, decision: ApprovalDecision::Cancel }] if request_id == "ctrl-bash");
    assert_ev!(feed(&mut m, r#"{"type":"control_cancel_request","request_id":"ctrl-ask"}"#).as_slice(), [AgentEvent::UserInputResolved { request_id, answers }] if request_id == "ctrl-ask" && answers.is_empty());
    assert!(
        m.build_approval_response("ctrl-bash", ApprovalDecision::Option("allow".into()))
            .is_none()
    );
    assert!(
        feed(
            &mut m,
            r#"{"type":"control_cancel_request","request_id":"ctrl-bash"}"#
        )
        .is_empty()
    );
}

#[test]
fn ask_user_question_parse_and_answer_wire_shape() {
    let mut m = Mapper::new();
    m.start_turn();
    let evs = feed(
        &mut m,
        r#"{"type":"control_request","request_id":"ctrl-9","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which color?","header":"Color","options":[{"label":"Red","description":"warm"},{"label":"Blue","description":""}],"multiSelect":false},{"header":"Free"}]}}}"#,
    );
    let (request_id, questions) = extract_ev!(evs.as_slice(), [AgentEvent::UserInputRequested { request_id, questions, .. }] => (request_id, questions));
    assert_eq!(
        (
            request_id.as_str(),
            questions.len(),
            questions[0].id.as_str(),
            questions[0].header.as_str(),
            questions[0].options.len(),
            questions[0].options[0].label.as_str(),
            questions[0].options[1].description.as_str(),
            questions[0].multi_select,
            questions[1].id.as_str(),
            questions[1].header.as_str(),
            questions[1].options.is_empty()
        ),
        (
            "ctrl-9",
            2,
            "Which color?",
            "Color",
            2,
            "Red",
            "",
            false,
            "q-1",
            "Free",
            true
        )
    );

    let mut answers = serde_json::Map::new();
    answers.insert("Which color?".into(), json!("Red"));
    let resp = m
        .build_user_input_response("ctrl-9", &answers)
        .expect("response");
    assert_eq!(
        (
            &resp["response"]["subtype"],
            &resp["response"]["request_id"],
            &resp["response"]["response"]["behavior"],
            &resp["response"]["response"]["updatedInput"]["answers"]["Which color?"],
            &resp["response"]["response"]["updatedInput"]["questions"][0]["header"]
        ),
        (
            &json!("success"),
            &json!("ctrl-9"),
            &json!("allow"),
            &json!("Red"),
            &json!("Color")
        )
    );
    assert!(m.build_user_input_response("ctrl-9", &answers).is_none());
}

#[test]
fn an_mcp_form_is_asked_as_questions_with_its_defaults_and_answered_in_its_types() {
    let form = r#"{"type":"control_request","request_id":"REQUEST","request":{"subtype":"elicitation","mcp_server_name":"deployer","message":"Where should this go?","mode":"form","requested_schema":{"type":"object","properties":{"public":{"type":"boolean","title":"Public","default":true},"region":{"type":"string","title":"Region","description":"A region code","default":"eu-west"},"replicas":{"type":"integer","minimum":1},"tier":{"type":"string","title":"Tier","oneOf":[{"const":"std","title":"Standard"},{"const":"pro","title":"Professional"}],"default":"pro"},"zones":{"type":"array","title":"Zones","items":{"type":"string","enum":["a","b","c"]}}},"required":["region"]},"property_order":["region","replicas","public","tier","zones"]}}"#;
    let mut m = Mapper::new();
    m.start_turn();
    let events = feed(&mut m, &form.replace("REQUEST", "elicit-1"));
    let question = |id: &str, header: &str, question: &str, options: &[&str]| UserInputQuestion {
        id: id.into(),
        header: header.into(),
        question: question.into(),
        options: options
            .iter()
            .map(|label| UserInputOption {
                label: (*label).into(),
                description: String::new(),
            })
            .collect(),
        multi_select: id == "zones",
        prefill: match id {
            "region" => Some("eu-west".into()),
            "public" => Some("true".into()),
            "tier" => Some("Professional".into()),
            _ => None,
        },
        optional: id != "region",
    };
    let asked_by = "deployer: Where should this go?";
    let (request_id, questions) = extract_ev!(events.as_slice(), [AgentEvent::UserInputRequested { request_id, parent_item_id: None, questions, delivery: UserInputDelivery::Blocking }] => (request_id, questions));
    assert_eq!(request_id, "elicit-1");
    assert_eq!(
        questions,
        &[
            question(
                "region",
                "Region",
                &format!("{asked_by}\n\nA region code"),
                &[]
            ),
            question("replicas", "replicas", asked_by, &[]),
            question("public", "Public", asked_by, &["true", "false"]),
            question("tier", "Tier", asked_by, &["Standard", "Professional"]),
            question("zones", "Zones", asked_by, &["a", "b", "c"])
        ]
    );
    assert!(m.take_outgoing().is_empty());

    let answers = j(
        r#"{"region":"us-east","replicas":"3","public":"true","tier":"Professional","zones":["a","c"]}"#,
    );
    assert_eq!(
        m.build_user_input_response("elicit-1", answers.as_object().unwrap()),
        Some(j(
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"elicit-1","response":{"action":"accept","content":{"region":"us-east","replicas":3,"public":true,"tier":"pro","zones":["a","c"]}}}}"#
        ))
    );

    feed(&mut m, &form.replace("REQUEST", "elicit-2"));
    assert_eq!(
        m.build_user_input_response("elicit-2", &serde_json::Map::new()),
        Some(j(
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"elicit-2","response":{"action":"cancel"}}}"#
        ))
    );

    let events = feed(
        &mut m,
        &form
            .replace("REQUEST", "elicit-3")
            .replace(r#","required":["region"]"#, ""),
    );
    let questions = extract_ev!(events.as_slice(), [AgentEvent::UserInputRequested { questions, .. }] => questions);
    assert!(questions.iter().all(|q| q.optional));
    let empty = j(r#"{"region":"","replicas":"","public":"","tier":"","zones":[]}"#);
    assert_eq!(
        m.build_user_input_response("elicit-3", empty.as_object().unwrap()),
        Some(j(
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"elicit-3","response":{"action":"accept","content":{}}}}"#
        ))
    );
}

#[test]
fn a_control_request_tcode_cannot_serve_is_answered() {
    let mut m = Mapper::new();
    m.start_turn();
    let events = feed(
        &mut m,
        r#"{"type":"control_request","request_id":"elicit-url","request":{"subtype":"elicitation","mcp_server_name":"tracker","message":"Sign in to continue","mode":"url","url":"https://tracker.example/authorize","elicitation_id":"el-7"}}"#,
    );
    assert_eq!(
        m.take_outgoing(),
        [j(
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"elicit-url","response":{"action":"decline"}}}"#
        )]
    );
    assert_ev!(events.as_slice(), [AgentEvent::Warning { message }] if ["tracker", "Sign in to continue", "https://tracker.example/authorize"].iter().all(|said| message.contains(said)));
    assert!(feed(&mut m, r#"{"type":"control_request","request_id":"mcp-1","request":{"subtype":"mcp_message","server_name":"tracker","message":{"jsonrpc":"2.0","id":1,"method":"ping"}}}"#).is_empty());
    assert_eq!(
        m.take_outgoing(),
        [j(
            r#"{"type":"control_response","response":{"subtype":"error","request_id":"mcp-1","error":"Unsupported control request subtype: mcp_message","error_code":"unsupported_request"}}"#
        )]
    );
}

#[test]
fn the_window_is_the_one_claude_code_compacts_against() {
    let result = r#"{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":2,"cache_read_input_tokens":11952,"cache_creation_input_tokens":11829,"output_tokens":5},"modelUsage":{"claude-opus-5-5":{"contextWindow":1000000,"canonicalModel":"claude-opus-5-5"}}}"#;
    let window = |events: &[AgentEvent]| {
        events.iter().find_map(|e| match e {
            AgentEvent::TurnCompleted { usage, .. } => usage.and_then(|u| u.context_window),
            AgentEvent::TokenUsage(u) => u.context_window,
            _ => None,
        })
    };
    let answer = |read: &Value| {
        format!(
            r#"{{"type":"control_response","response":{{"subtype":"success","request_id":"{}","response":{{"model":"claude-opus-5-5","maxTokens":400000,"rawMaxTokens":400000,"autoWindow":400000,"autoCompactThreshold":367000,"isAutoCompactEnabled":true,"totalTokens":23783}}}}}}"#,
            req_id(read)
        )
    };
    let mut m = Mapper::new();
    m.start_turn();
    assert_eq!(window(&feed(&mut m, result)), Some(1_000_000));
    let [read] = m.take_outgoing().try_into().expect("one read");
    assert_eq!(read["request"], j(r#"{"subtype":"get_context_usage"}"#));
    assert_eq!(window(&feed(&mut m, &answer(&read))), Some(400_000));
    m.start_turn();
    assert_eq!(window(&feed(&mut m, result)), Some(400_000));
    let [read] = m.take_outgoing().try_into().expect("one read");
    assert!(feed(&mut m, &answer(&read)).is_empty());
}

#[test]
fn interrupted_result_status() {
    let err = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"provider failed"}"#;
    let mut idle = Mapper::new();
    idle.interrupt_request();
    let idle_result = feed(&mut idle, err);
    assert_ev!(&idle_result[0], AgentEvent::Error { message, fatal: false } if message.contains("provider failed"));
    assert_ev!(
        turn_completed_after_count(&idle_result, 0),
        AgentEvent::TurnCompleted {
            status: TurnStatus::Failed,
            ..
        }
    );

    let mut m = Mapper::new();
    m.start_turn();
    m.interrupt_request();
    assert_ev!(
        turn_completed_after_count(&feed(&mut m, err), 0),
        AgentEvent::TurnCompleted {
            status: TurnStatus::Interrupted,
            ..
        }
    );
}

#[test]
fn full_fixture_trace_parses() {
    let mut m = Mapper::new();
    let (mut all, mut turn_id, mut approvals) = (Vec::new(), None, 0);
    for line in include_str!("../../tests/fixtures/claude/tool_use_trace.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        for event in feed(&mut m, line) {
            if let AgentEvent::TurnStarted { turn_id: started } = &event {
                turn_id = Some(started.clone());
            }
            if let AgentEvent::ApprovalRequested(request) = &event {
                approvals += 1;
                let changes =
                    extract_ev!(&request.kind, ApprovalKind::FileChange { changes } => changes);
                assert_eq!(
                    (
                        request.id.as_str(),
                        &request.turn_id,
                        changes.len(),
                        changes[0].path.as_str(),
                        request.reason.as_deref()
                    ),
                    (
                        "00000000-0000-4000-8000-000000000047",
                        &turn_id,
                        1,
                        "/home/user/project/hello.txt",
                        None
                    )
                );
                assert!(turn_id.is_some());
                assert_eq!(
                    m.build_approval_response(
                        &request.id,
                        ApprovalDecision::Option("allow".into())
                    )
                    .unwrap(),
                    j(
                        r#"{"type":"control_response","response":{"subtype":"success","request_id":"00000000-0000-4000-8000-000000000047","response":{"behavior":"allow","updatedInput":{"file_path":"/home/user/project/hello.txt","content":"hi\n"}}}}"#
                    )
                );
                assert!(
                    m.build_approval_response(
                        &request.id,
                        ApprovalDecision::Option("allow".into())
                    )
                    .is_none()
                );
            }
            all.push(event);
        }
    }
    assert_any_ev!(all, AgentEvent::SessionStarted { .. });
    assert_eq!(approvals, 1);
    let changes: Vec<_> = all
        .iter()
        .filter_map(|e| {
            let (phase, item) = match e {
                AgentEvent::ItemStarted(i) => ("started", i),
                AgentEvent::ItemCompleted(i) => ("completed", i),
                _ => return None,
            };
            let ItemContent::FileChange {
                changes, status, ..
            } = &item.content
            else {
                return None;
            };
            Some((phase, item.id.as_str(), *status, changes.as_slice()))
        })
        .collect();
    let expected = [FileChange {
        path: "/home/user/project/hello.txt".into(),
        kind: FileChangeKind::Create,
        diff: Some("+hi".into()),
    }];
    assert_eq!(
        changes,
        [
            (
                "started",
                "toolu_010000000000000000000019",
                ItemStatus::InProgress,
                expected.as_slice()
            ),
            (
                "completed",
                "toolu_010000000000000000000019",
                ItemStatus::Completed,
                expected.as_slice()
            )
        ]
    );
    assert_any_ev!(
        all,
        AgentEvent::TurnCompleted {
            status: TurnStatus::Completed,
            ..
        }
    );
}

fn subagent_snapshots<'a>(events: &'a [AgentEvent], id: &str) -> Vec<&'a ThreadItem> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ItemStarted(i)
            | AgentEvent::ItemUpdated(i)
            | AgentEvent::ItemCompleted(i)
                if i.id == id && matches!(i.content, ItemContent::Subagent { .. }) =>
            {
                Some(i)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn background_subagent_terminal_waits_for_tail_flush_and_notified_output() {
    const SPAWN: &str = "toolu_010000000000000000000002";
    const RECORDED_OUTPUT: &str = "/tmp/claude-1000/-home-user-project/00000000-0000-4000-8000-000000000002/tasks/a0000000000000001.output";
    let trace =
        include_str!("../../tests/fixtures/claude/subagent_handback_background_trace.jsonl");
    let mut mapper = Mapper::new();
    let events = feed_all(&mut mapper, trace.replace(RECORDED_OUTPUT, "").lines());
    assert!(!mapper.take_tail_requests().iter().any(
        |req| matches!(req, TailRequest::PreferPath { path, .. } if path.as_os_str().is_empty())
    ));
    assert!(subagent_snapshots(&events, SPAWN).iter().all(|i| matches!(
        i.content,
        ItemContent::Subagent {
            status: ItemStatus::InProgress,
            ..
        }
    )));
    assert_any_ev!(events, AgentEvent::ItemBackgrounded { item_id, parent_item_id: None } if item_id == SPAWN);
    assert_any_ev!(events, AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::ToolCall { status: ItemStatus::Completed, .. }, .. }) if *id == format!("{SPAWN}:toolu_010000000000000000000003"));

    let mut tail = crate::subagent_tail::TranscriptMapper::new(SPAWN);
    let child = format!("\"parent_tool_use_id\":\"{SPAWN}\"");
    let transcript_lines: Vec<_> = trace.lines().filter(|l| l.contains(&child)).collect();
    let tail_events: Vec<_> = transcript_lines
        .iter()
        .flat_map(|l| tail.map_value(&j(l)))
        .collect();
    assert!(!tail_events.is_empty());
    let flushed = mapper.on_tail_notice(SubagentTailNotice {
        parent_id: SPAWN.into(),
        events: tail_events,
        model: None,
        user_rows: 0,
        stopped: true,
    });
    assert!(
        flushed
            .iter()
            .all(|e| !matches!(e, AgentEvent::ItemStarted(_)))
    );
    assert_ev!(flushed.last(), Some(AgentEvent::ItemUpdated(ThreadItem { id, content: ItemContent::Subagent { status: ItemStatus::Completed, .. }, .. })) if id == SPAWN);

    let root = TempDir::new("tcode-notified-output");
    let output_file = root.path().join("a0000000000000001.output");
    std::fs::write(&output_file, format!("{}\n", transcript_lines.join("\n"))).unwrap();
    let escaped = serde_json::to_string(output_file.to_str().unwrap()).unwrap();
    let rewritten = trace.replace(RECORDED_OUTPUT, escaped.trim_matches('"'));
    let clock = crate::ManualClock::starting_at(std::time::UNIX_EPOCH).clock();
    smol::block_on(async {
        let mut mapper = Mapper::new();
        let (mut tailers, (tail_tx, tail_rx), mut tailed) =
            (HashMap::new(), smol::channel::unbounded(), Vec::new());
        for line in rewritten.lines() {
            feed(&mut mapper, line);
            let requests = mapper.take_tail_requests();
            let stops = tailers.contains_key(SPAWN)
                && requests
                    .iter()
                    .any(|r| matches!(r, TailRequest::Stop { .. }));
            process_tail_requests(
                requests,
                &mut tailers,
                &HashMap::new(),
                None,
                &clock,
                &tail_tx,
            )
            .await;
            if !stops {
                continue;
            }
            while let Ok(notice) = tail_rx.recv().await {
                tailed.extend(notice.events.iter().cloned());
                let stopped = notice.stopped;
                mapper.on_tail_notice(notice);
                if stopped {
                    tailers.remove(SPAWN);
                    break;
                }
            }
        }
        assert!(tailers.is_empty());
        assert_any_ev!(tailed, AgentEvent::ItemCompleted(ThreadItem { id, .. }) if *id == format!("{SPAWN}:toolu_010000000000000000000003"));
    });
}

#[test]
fn resumed_subagent_keeps_its_spawn_identity_across_parent_restart() {
    smol::block_on(async {
        let temp = TempDir::new("tcode-resumed-agent");
        let dir = temp.path().join("projects/project/session/subagents");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agent-child.meta.json"), r#"{"agentType":"general-purpose","description":"Audit routing","toolUseId":"spawn","spawnDepth":1,"requestShape":"background","requestNonInteractive":true}"#).unwrap();
        for restart in [true, false] {
            let mut mapper = Mapper::new();
            if !restart {
                feed_all(
                    &mut mapper,
                    [
                        r#"{"type":"assistant","message":{"id":"initial","content":[{"type":"tool_use","id":"spawn","name":"Agent","input":{"description":"Audit routing","subagent_type":"general-purpose"}}]}}"#,
                        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"spawn","content":"Launched"}]},"tool_use_result":{"status":"async_launched","agentId":"child"}}"#,
                        r#"{"type":"system","subtype":"task_notification","task_id":"child","tool_use_id":"spawn","status":"completed"}"#,
                    ],
                );
            }
            let mut events = Vec::new();
            for line in [
                r#"{"type":"assistant","message":{"id":"resume-message","content":[{"type":"tool_use","id":"send","name":"SendMessage","input":{"to":"child","message":"Continue the audit"}}]}}"#,
                r#"{"type":"user","session_id":"session","message":{"content":[{"type":"tool_result","tool_use_id":"send","content":[{"type":"text","text":"{\"success\":true,\"resumedAgentId\":\"child\"}"}]}]},"tool_use_result":{"success":true,"resumedAgentId":"child"}}"#,
                r#"{"type":"system","subtype":"task_notification","session_id":"session","task_id":"child","tool_use_id":"send","status":"completed","summary":"Audit complete"}"#,
            ] {
                events.extend(
                    mapper
                        .on_wire_message(j(line), restart.then_some(temp.path()))
                        .await,
                );
            }
            assert_any_ev!(events, AgentEvent::ItemUpdated(ThreadItem { id, content: ItemContent::Subagent { status: ItemStatus::Completed, .. }, .. }) if id == "spawn");
            assert_any_ev!(events, AgentEvent::ItemUpdated(ThreadItem { id, content: ItemContent::Subagent { status: ItemStatus::InProgress, .. }, .. }) if id == "spawn");
            assert_any_ev!(events, AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::ToolCall { status: ItemStatus::Completed, .. }, .. }) if id == "send");
        }
    });
}

#[test]
fn a_subagents_background_agent_stays_with_that_subagent() {
    smol::block_on(async {
        let temp = TempDir::new("tcode-nested-bg");
        let dir = temp.path().join("projects/project/session/subagents");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agent-a-child.meta.json"), r#"{"agentType":"general-purpose","description":"Check the UI","toolUseId":"toolu_child","spawnDepth":1,"requestShape":"background","requestNonInteractive":true}"#).unwrap();
        std::fs::write(dir.join("agent-a-nested.meta.json"), r#"{"agentType":"general-purpose","description":"Visual check: headless screenshots","toolUseId":"toolu_nested","parentAgentId":"a-child","spawnDepth":2,"requestShape":"background","requestNonInteractive":true}"#).unwrap();
        for metadata in [Some(temp.path()), None] {
            let mut mapper = Mapper::new();
            let mut events = Vec::new();
            for line in [
                r#"{"type":"assistant","session_id":"session","message":{"id":"msg-spawn","content":[{"type":"tool_use","id":"toolu_child","name":"Agent","input":{"description":"Check the UI","prompt":"Check the UI.","subagent_type":"general-purpose","run_in_background":true}}]}}"#,
                r#"{"type":"system","subtype":"task_started","session_id":"session","task_id":"a-child","tool_use_id":"toolu_child","description":"Check the UI","subagent_type":"general-purpose","is_backgrounded":true,"spawn_depth":1,"task_type":"local_agent","prompt":"Check the UI."}"#,
                r#"{"type":"user","session_id":"session","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_child","content":"Async agent launched successfully.\nagentId: a-child"}]},"tool_use_result":{"isAsync":true,"status":"async_launched","agentId":"a-child"}}"#,
                r#"{"type":"system","subtype":"task_started","session_id":"session","task_id":"a-nested","tool_use_id":"toolu_nested","description":"Visual check: headless screenshots","subagent_type":"general-purpose","is_backgrounded":true,"spawn_depth":2,"parent_task_id":"a-child","task_type":"local_agent","prompt":"Take headless screenshots."}"#,
                r#"{"type":"system","subtype":"background_tasks_changed","session_id":"session","tasks":[{"task_id":"a-child","task_type":"local_agent","subagent_type":"general-purpose","description":"Check the UI"},{"task_id":"a-nested","task_type":"local_agent","subagent_type":"general-purpose","description":"Visual check: headless screenshots","parent_task_id":"a-child"}]}"#,
            ] {
                events.extend(mapper.on_wire_message(j(line), metadata).await);
            }
            let mut child = crate::subagent_tail::TranscriptMapper::new("toolu_child");
            let transcript = [
                r#"{"type":"assistant","message":{"id":"msg-child","content":[{"type":"tool_use","id":"toolu_nested","name":"Agent","input":{"description":"Visual check: headless screenshots","prompt":"Take headless screenshots.","subagent_type":"general-purpose","run_in_background":true}}]}}"#,
                r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_nested","content":[{"type":"text","text":"Async agent launched successfully.\nagentId: a-nested"}]}]}}"#,
            ].into_iter().flat_map(|l| child.map_value(&j(l))).collect();
            events.extend(mapper.on_tail_notice(SubagentTailNotice {
                parent_id: "toolu_child".into(),
                events: transcript,
                model: None,
                user_rows: 0,
                stopped: false,
            }));
            events.extend(mapper.on_wire_message(j(r#"{"type":"system","subtype":"task_notification","session_id":"session","task_id":"a-nested","tool_use_id":"toolu_nested","status":"completed","output_file":"","summary":"Screenshots taken"}"#), metadata).await);
            events.extend(mapper.on_tail_notice(SubagentTailNotice {
                parent_id: "toolu_nested".into(),
                events: Vec::new(),
                model: None,
                user_rows: 0,
                stopped: true,
            }));

            let snapshots: Vec<_> = events
                .iter()
                .filter_map(|e| match e {
                    AgentEvent::ItemStarted(i)
                    | AgentEvent::ItemUpdated(i)
                    | AgentEvent::ItemCompleted(i)
                        if matches!(i.content, ItemContent::Subagent { .. }) =>
                    {
                        Some(i)
                    }
                    _ => None,
                })
                .collect();
            assert!(
                snapshots
                    .iter()
                    .filter(|i| i.parent_item_id.is_none())
                    .all(|i| i.id == "toolu_child")
            );
            let nested: Vec<_> = snapshots
                .iter()
                .filter(|i| i.id == "toolu_nested")
                .collect();
            assert_ev!(nested.first(), Some(ThreadItem { parent_item_id: Some(parent), content: ItemContent::Subagent { description, status: ItemStatus::InProgress, .. }, .. }) if parent == "toolu_child" && description == "Visual check: headless screenshots");
            assert_ev!(nested.last(), Some(ThreadItem { content: ItemContent::Subagent { status: ItemStatus::Completed, summary: Some(summary), .. }, .. }) if summary == "Screenshots taken");
            assert_any_ev!(events, AgentEvent::ItemBackgrounded { item_id, parent_item_id: Some(parent) } if item_id == "toolu_nested" && parent == "toolu_child");
        }
    });
}

#[test]
fn nested_foreground_subagent_completes_on_the_childs_tool_result() {
    let mut mapper = Mapper::new();
    let events = feed_all(
        &mut mapper,
        [
            r#"{"type":"assistant","message":{"id":"msg-spawn","content":[{"type":"tool_use","id":"toolu_child","name":"Agent","input":{"description":"Audit","prompt":"Audit routing.","subagent_type":"Explore"}}]}}"#,
            r#"{"type":"assistant","parent_tool_use_id":"toolu_child","message":{"id":"msg-child-1","content":[{"type":"tool_use","id":"toolu_list","name":"ListAgents","input":{}},{"type":"tool_use","id":"toolu_nested","name":"Agent","input":{"description":"Check tests","prompt":"Check the tests.","subagent_type":"Explore"}}]}}"#,
            r#"{"type":"user","parent_tool_use_id":"toolu_child","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_list","content":"none"},{"type":"tool_result","tool_use_id":"toolu_nested","content":[{"type":"text","text":"Tests   are\ngreen."}]}]}}"#,
        ],
    );
    assert_any_ev!(events, AgentEvent::ItemStarted(ThreadItem { id, parent_item_id: Some(parent), content: ItemContent::ToolCall { name, .. }, .. }) if id == "toolu_child:toolu_list" && parent == "toolu_child" && name == "ListAgents");
    assert_ev!(events.last(), Some(AgentEvent::ItemCompleted(ThreadItem { id, parent_item_id: Some(parent), content: ItemContent::Subagent { agent_type, status: ItemStatus::Completed, summary: Some(summary), .. }, .. })) if id == "toolu_nested" && parent == "toolu_child" && agent_type == "Explore" && summary == "Tests   are\ngreen.");
}

fn replay_subagent_trace<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<AgentEvent> {
    let mut mapper = Mapper::new();
    let mut events = feed_all(&mut mapper, lines);
    for request in mapper.take_tail_requests() {
        if let TailRequest::Stop { parent_id } = request {
            events.extend(mapper.on_tail_notice(SubagentTailNotice {
                parent_id,
                events: Vec::new(),
                model: None,
                user_rows: 0,
                stopped: true,
            }));
        }
    }
    events
}

#[track_caller]
fn settled_summary(events: &[AgentEvent], id: &str) -> Option<String> {
    let (mut shown, mut settled) = (None, false);
    for event in events {
        if let AgentEvent::ItemUpdated(item) | AgentEvent::ItemCompleted(item) = event
            && item.id == id
            && let ItemContent::Subagent {
                status, summary, ..
            } = &item.content
        {
            shown = summary.clone().or(shown);
            settled |= *status == ItemStatus::Completed;
        }
    }
    assert!(settled, "{id} never settled: {events:?}");
    shown
}

#[track_caller]
fn assert_no_handback_note(events: &[AgentEvent]) {
    for event in events {
        if let AgentEvent::ItemUpdated(item) | AgentEvent::ItemCompleted(item) = event
            && let ItemContent::Subagent {
                summary: Some(summary),
                ..
            } = &item.content
        {
            assert!(!is_handback_note(summary), "{event:?}");
        }
    }
}

#[test]
fn subagent_handbacks_preserve_lifecycle_children_summaries_and_warnings() {
    let fg = include_str!("../../tests/fixtures/claude/subagent_handback_trace.jsonl");
    let flagged = fg
        .replace("\"handback\":\"send\"", "\"handback\":\"flagged\"")
        .replace(
            "{\"text\":\"PONG-FG-REPORT",
            "{\"warning\":\"SECURITY WARNING\",\"text\":\"PONG-FG-REPORT",
        );
    let mut fg_mapper = Mapper::new();
    let fg_events = feed_all(&mut fg_mapper, fg.lines());
    const FG: &str = "toolu_010000000000000000000007";
    assert!(
        !fg_events
            .iter()
            .any(|e| matches!(e, AgentEvent::ItemBackgrounded { .. }))
    );
    assert!(subagent_snapshots(&fg_events, FG).iter().all(|i| matches!(
        i.content,
        ItemContent::Subagent {
            status: ItemStatus::InProgress,
            ..
        }
    )));
    let children: Vec<_> = fg_events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ItemStarted(i) | AgentEvent::ItemCompleted(i)
                if i.parent_item_id.as_deref() == Some(FG) =>
            {
                Some(&i.content)
            }
            _ => None,
        })
        .collect();
    assert!(children.iter().any(|c| matches!(c, ItemContent::UserMessage { text, .. } if text.starts_with("Your report is two lines"))));
    assert!(children.iter().any(|c| matches!(c, ItemContent::ToolCall { name, status: ItemStatus::Completed, .. } if name == "SubagentHandback")));
    let flushed = fg_mapper.on_tail_notice(SubagentTailNotice {
        parent_id: FG.into(),
        events: Vec::new(),
        model: None,
        user_rows: 0,
        stopped: true,
    });
    assert_ev!(subagent_snapshots(&flushed, FG).last(), Some(ThreadItem { parent_item_id: None, content: ItemContent::Subagent { status: ItemStatus::Completed, model: Some(m), .. }, .. }) if m == "claude-sonnet-5-5");

    type HandbackCase<'a> = (&'a str, &'a [(&'a str, Option<&'a str>)], bool);
    let cases: [HandbackCase<'_>; 7] = [
        (fg, &[(FG, Some("PONG-FG-REPORT\nsecond-line"))], true),
        (
            include_str!("../../tests/fixtures/claude/subagent_handback_background_trace.jsonl"),
            &[("toolu_010000000000000000000002", Some("PONG-BG-REPORT"))],
            true,
        ),
        (
            include_str!("../../tests/fixtures/claude/subagent_handback_nested_trace.jsonl"),
            &[
                ("toolu_010000000000000000000005", Some("PONG-INNER-REPORT")),
                ("toolu_010000000000000000000004", Some("PONG-OUTER-REPORT")),
            ],
            true,
        ),
        (
            include_str!("../../tests/fixtures/claude/subagent_withheld_trace.jsonl"),
            &[("toolu_010000000000000000000013", None)],
            true,
        ),
        (
            include_str!("../../tests/fixtures/claude/subagent_withheld_nested_trace.jsonl"),
            &[
                ("toolu_010000000000000000000011", None),
                ("toolu_010000000000000000000010", Some("OUTER-REPORT")),
            ],
            true,
        ),
        (
            include_str!("../../tests/fixtures/claude/subagent_text_end_trace.jsonl"),
            &[("toolu_010000000000000000000009", Some("PONG-FG-REPORT"))],
            false,
        ),
        (
            &flagged,
            &[(FG, Some("SECURITY WARNING\n\nPONG-FG-REPORT\nsecond-line"))],
            false,
        ),
    ];
    for (trace, expected, check_no_note) in cases {
        let events = replay_subagent_trace(trace.lines());
        for &(id, summary) in expected {
            assert_eq!(settled_summary(&events, id).as_deref(), summary, "{id}");
        }
        if check_no_note {
            assert_no_handback_note(&events);
        }
    }
}

#[test]
fn subagent_tail_prefer_path_does_not_replay_a_discovered_transcript() {
    let temp = TempDir::new("tcode-subagent-tail");
    let subagents = temp.path().join("projects/session-tail/subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    let transcript = "{\"type\":\"user\",\"message\":{\"content\":\"go\"}}\n{\"type\":\"assistant\",\"message\":{\"id\":\"m1\",\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}\n";
    std::fs::write(
        subagents.join("agent-x.meta.json"),
        r#"{"toolUseId":"toolu_tail"}"#,
    )
    .unwrap();
    std::fs::write(subagents.join("agent-x.jsonl"), transcript).unwrap();
    let output_file = temp.path().join("task.output");
    std::fs::write(&output_file, transcript).unwrap();

    smol::block_on(async {
        let (control, control_rx) = smol::channel::unbounded();
        let (notice_tx, notices) = smol::channel::unbounded();
        smol::spawn(run_subagent_tail(
            TailSubject {
                parent_id: "toolu_tail".into(),
                task_id: "task-tail".into(),
                session_id: "session-tail".into(),
                user_rows: 0,
            },
            Some(temp.path().to_path_buf()),
            crate::ManualClock::starting_at(std::time::UNIX_EPOCH).clock(),
            control_rx,
            notice_tx,
        ))
        .detach();
        let first = notices.recv().await.unwrap();
        assert!((first.events.len() == 2) && !first.stopped);
        control
            .send(TailControl::PreferPath(output_file))
            .await
            .unwrap();
        control.send(TailControl::Stop).await.unwrap();
        let mut after = Vec::new();
        while let Ok(notice) = notices.recv().await {
            after.extend(notice.events);
            if notice.stopped {
                break;
            }
        }
        assert!(
            after.is_empty(),
            "preferred path must not be re-read: {after:?}"
        );
    });
}

#[test]
fn a_subagent_tail_reads_rows_written_after_its_agent_ended_or_moved_to_a_retry() {
    let temp = TempDir::new("tcode-subagent-drain");
    let (first, retry) = (
        temp.path().join("agent-a.jsonl"),
        temp.path().join("agent-b.jsonl"),
    );
    let append = |path: &Path, text: &str| {
        use std::io::Write as _;
        let row = json!({"type":"assistant","message":{"id":text,"content":[{"type":"text","text":text}]}});
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(file, "{row}").unwrap();
    };
    let texts = |notice: &SubagentTailNotice| -> (Vec<String>, bool) {
        let texts = notice
            .events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::ItemCompleted(ThreadItem {
                    content: ItemContent::AssistantMessage { text, .. },
                    ..
                }) => Some(text.clone()),
                _ => None,
            })
            .collect();
        (texts, notice.stopped)
    };
    let read = |names: &[&str], stopped: bool| {
        (
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>(),
            stopped,
        )
    };
    append(&first, "a1");
    let clock = crate::ManualClock::starting_at(std::time::UNIX_EPOCH);
    smol::block_on(async {
        let (control, control_rx) = smol::channel::unbounded();
        let (notice_tx, notices) = smol::channel::unbounded();
        control
            .send(TailControl::PreferPath(first.clone()))
            .await
            .unwrap();
        smol::spawn(run_subagent_tail(
            TailSubject {
                parent_id: "spawn".into(),
                task_id: "a".into(),
                session_id: "session".into(),
                user_rows: 0,
            },
            None,
            clock.clock(),
            control_rx,
            notice_tx,
        ))
        .detach();
        let received = || async { Some(texts(&notices.recv().await.unwrap())) };
        let polled = || async {
            clock.advance_to_next_timer().await;
            smol::future::or(received(), async {
                clock.next_timer().await;
                notices.try_recv().ok().map(|notice| texts(&notice))
            })
            .await
        };
        assert_eq!(received().await, Some(read(&["a1"], false)));

        append(&first, "a2");
        control.send(TailControl::Drain).await.unwrap();
        assert_eq!(received().await, Some(read(&["a2"], false)));

        append(&first, "a3");
        control.send(TailControl::Follow("b".into())).await.unwrap();
        assert_eq!(received().await, Some(read(&["a3"], false)));
        append(&retry, "b1");
        control
            .send(TailControl::PreferPath(retry.clone()))
            .await
            .unwrap();
        assert_eq!(received().await, Some(read(&["b1"], false)));
        append(&first, "a4");
        assert_eq!(polled().await, Some(read(&["a4"], false)));
        append(&first, "a5");
        append(&retry, "b2");
        assert_eq!(polled().await, Some(read(&["b2"], false)));

        append(&retry, "b3");
        control.send(TailControl::Drain).await.unwrap();
        assert_eq!(received().await, Some(read(&["b3"], false)));
        append(&retry, "b4");
        assert_eq!(polled().await, Some(read(&["b4"], true)));
        assert!(notices.recv().await.is_err());
    });
}

#[test]
fn turn_acceptance_requires_a_flushed_write_and_steer_failures_remain_fatal() {
    smol::block_on(async {
        use std::{
            io,
            pin::Pin,
            task::{Context, Poll},
        };
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum FailurePoint {
            Write,
            Flush,
        }
        #[derive(Default)]
        struct DeterministicWriter {
            failure: Option<FailurePoint>,
            bytes: Vec<u8>,
        }
        impl AsyncWrite for DeterministicWriter {
            fn poll_write(
                mut self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
                bytes: &[u8],
            ) -> Poll<io::Result<usize>> {
                if self.failure == Some(FailurePoint::Write) {
                    Poll::Ready(Err(io::Error::other("deterministic write failure")))
                } else {
                    self.bytes.extend_from_slice(bytes);
                    Poll::Ready(Ok(bytes.len()))
                }
            }
            fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
                if self.failure == Some(FailurePoint::Flush) {
                    Poll::Ready(Err(io::Error::other("deterministic flush failure")))
                } else {
                    Poll::Ready(Ok(()))
                }
            }
            fn poll_close(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
                Poll::Ready(Ok(()))
            }
        }

        let message = user_message("deliver", &[]);
        let (event_tx, event_rx) = smol::channel::unbounded();
        let mut writer = DeterministicWriter::default();
        write_turn_message(&mut writer, &message, 42, &event_tx)
            .await
            .unwrap();
        assert_ev!(
            event_rx.recv().await.unwrap(),
            AgentEvent::TurnAccepted { delivery_id: 42 }
        );
        assert_eq!(writer.bytes.last(), Some(&b'\n'));

        let (event_tx, event_rx) = smol::channel::unbounded();
        assert!(
            write_turn_message(
                &mut DeterministicWriter {
                    failure: Some(FailurePoint::Flush),
                    ..Default::default()
                },
                &message,
                43,
                &event_tx
            )
            .await
            .is_err()
        );
        assert!(event_rx.try_recv().is_err());

        let message = user_message("redirect", &[]);
        for (failure, id) in [
            (None, "steer-ok"),
            (Some(FailurePoint::Write), "steer-write-failed"),
            (Some(FailurePoint::Flush), "steer-flush-failed"),
        ] {
            let (event_tx, event_rx) = smol::channel::unbounded();
            let (mut mapper, mut writer) = (
                Mapper::new(),
                DeterministicWriter {
                    failure,
                    ..Default::default()
                },
            );
            write_steering_message(&mut writer, &message, id.into(), &mut mapper, &event_tx).await;
            if failure.is_some() {
                assert_ev!(
                    event_rx.recv().await.unwrap(),
                    AgentEvent::Error { fatal: true, .. }
                );
            } else {
                assert_eq!(writer.bytes.last(), Some(&b'\n'));
            }
            assert!(event_rx.try_recv().is_err(), "{id}: no extra steer ack");
        }
    });
}

fn accepted_request_ids(events: &[AgentEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::SteerAccepted { request_id } => Some(request_id.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_stopping_claude_has_read_only_the_steers_it_echoes() {
    let mut mapper = Mapper::new();
    mapper.stopping = true;
    mapper
        .pending_steers
        .extend(["unread".into(), "read".into()]);
    mapper.steer_uuids.insert("echo".into(), "read".into());
    let requesting = r#"{"type":"system","subtype":"status","status":"requesting","uuid":"checkpoint","session_id":"session"}"#;
    assert!(accepted_request_ids(&feed(&mut mapper, requesting)).is_empty());
    let echo = r#"{"type":"user","uuid":"echo","message":{"role":"user","content":[{"type":"text","text":"redirect"}]},"session_id":"session"}"#;
    assert_eq!(accepted_request_ids(&feed(&mut mapper, echo)), ["read"]);
}

#[test]
fn steer_acceptance_uses_request_boundaries_with_a_legacy_assistant_fallback() {
    let requesting = r#"{"type":"system","subtype":"status","status":"requesting","uuid":"checkpoint","session_id":"session"}"#;
    let assistant = r#"{"type":"assistant","message":{"model":"claude-opus-4-8","id":"msg","content":[{"type":"text","text":"response"}]},"session_id":"session"}"#;
    for current_cli in [false, true] {
        let mut mapper = Mapper::new();
        if current_cli {
            assert!(feed(&mut mapper, requesting).is_empty());
        }
        mapper
            .pending_steers
            .extend(["first".into(), "second".into()]);
        assert!(
            accepted_request_ids(&feed(
                &mut mapper,
                r#"{"type":"result","subtype":"success","is_error":false,"session_id":"session"}"#
            ))
            .is_empty()
        );
        let events = feed(&mut mapper, assistant);
        if current_cli {
            assert!(accepted_request_ids(&events).is_empty());
            assert_eq!(
                accepted_request_ids(&feed(&mut mapper, requesting)),
                ["first", "second"]
            );
        } else {
            assert_eq!(accepted_request_ids(&events), ["first", "second"]);
        }
        assert!(accepted_request_ids(&feed(&mut mapper, requesting)).is_empty());
        assert!(accepted_request_ids(&feed(&mut mapper, assistant)).is_empty());
    }
}

struct WorkflowReplay {
    _home: TempDir,
    claude_dir: PathBuf,
    trace: Vec<String>,
    fed: usize,
    rows: Vec<(String, PathBuf, String)>,
    mapper: Mapper,
    clock: std::sync::Arc<crate::ManualClock>,
    tailers: HashMap<String, smol::channel::Sender<TailControl>>,
    tail_user_rows: HashMap<String, u64>,
    tail_tx: smol::channel::Sender<SubagentTailNotice>,
    tail_rx: smol::channel::Receiver<SubagentTailNotice>,
    events: Vec<AgentEvent>,
}

impl WorkflowReplay {
    fn new(name: &str) -> Self {
        let fixtures = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/claude"
        ));
        let home = TempDir::new("tcode-workflow");
        let claude_dir = home.path().join("claude");
        let json_path = |path: &Path| {
            serde_json::to_string(path.to_str().unwrap())
                .unwrap()
                .trim_matches('"')
                .to_owned()
        };
        let trace: Vec<String> =
            std::fs::read_to_string(fixtures.join(format!("{name}_trace.jsonl")))
                .unwrap()
                .replace("/home/user/.claude", &json_path(&claude_dir))
                .lines()
                .map(str::to_owned)
                .collect();
        let mut rows = Vec::new();
        for line in trace.iter().map(|line| j(line)) {
            let Some(dir) = line
                .str_ptr("/tool_use_result/transcriptDir")
                .map(Path::new)
            else {
                continue;
            };
            std::fs::create_dir_all(dir).unwrap();
            for transcript in std::fs::read_dir(fixtures.join(name)).unwrap() {
                let transcript = transcript.unwrap().path();
                if transcript.extension().is_some_and(|ext| ext == "jsonl") {
                    let path = dir.join(transcript.file_name().unwrap());
                    std::fs::write(&path, "").unwrap();
                    for row in std::fs::read_to_string(&transcript).unwrap().lines() {
                        let stamp = j(row).str_owned("timestamp").unwrap();
                        rows.push((stamp, path.clone(), format!("{row}\n")));
                    }
                }
            }
        }
        rows.sort();
        let (tail_tx, tail_rx) = smol::channel::unbounded();
        Self {
            _home: home,
            claude_dir,
            trace,
            fed: 0,
            rows,
            mapper: Mapper::new(),
            clock: crate::ManualClock::starting_at(std::time::UNIX_EPOCH),
            tailers: HashMap::new(),
            tail_user_rows: HashMap::new(),
            tail_tx,
            tail_rx,
            events: Vec::new(),
        }
    }

    fn write_rows_before(&mut self, stamp: Option<&str>) {
        let due = self
            .rows
            .iter()
            .take_while(|(at, ..)| stamp.is_none_or(|stamp| at.as_str() < stamp))
            .count();
        for (_, path, row) in self.rows.drain(..due) {
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            file.write_all(row.as_bytes()).unwrap();
        }
    }

    async fn feed_through(&mut self, end: usize) {
        while self.fed < end {
            let line = j(&self.trace[self.fed]);
            self.fed += 1;
            self.feed(line).await;
        }
    }

    async fn feed(&mut self, line: Value) {
        if let Some(stamp) = line.str_at("written_at") {
            self.write_rows_before(Some(stamp));
        }
        let claude_dir = self.claude_dir.clone();
        self.events
            .extend(self.mapper.on_wire_message(line, Some(&claude_dir)).await);
        self.process_tail_requests().await;
    }

    async fn process_tail_requests(&mut self) {
        process_tail_requests(
            self.mapper.take_tail_requests(),
            &mut self.tailers,
            &self.tail_user_rows,
            Some(&self.claude_dir),
            &self.clock.clock(),
            &self.tail_tx,
        )
        .await;
    }

    async fn take(&mut self, notice: SubagentTailNotice) -> bool {
        let stopped = notice.stopped;
        if stopped {
            self.tailers.remove(&notice.parent_id);
            self.tail_user_rows
                .insert(notice.parent_id.clone(), notice.user_rows);
        }
        self.events.extend(self.mapper.on_tail_notice(notice));
        self.process_tail_requests().await;
        stopped
    }

    async fn next_notice(&self) -> SubagentTailNotice {
        loop {
            let (notices, clock) = (&self.tail_rx, &self.clock);
            let notice = smol::future::or(async { notices.recv().await.ok() }, async {
                clock.advance_to_next_timer().await;
                None
            })
            .await;
            if let Some(notice) = notice {
                return notice;
            }
        }
    }

    async fn read_until(&mut self, read: impl Fn(&AgentEvent) -> bool) -> bool {
        loop {
            let notice = self.tail_rx.recv().await.unwrap();
            let found = notice.events.iter().any(&read);
            let stopped = self.take(notice).await;
            if found {
                return stopped;
            }
        }
    }

    async fn finish(mut self) -> Vec<AgentEvent> {
        self.feed_through(self.trace.len()).await;
        self.write_rows_before(None);
        while !self.tailers.is_empty() {
            let (notices, clock) = (&self.tail_rx, &self.clock);
            let notice = smol::future::or(async { notices.recv().await.ok() }, async {
                clock.advance_to_next_timer().await;
                None
            })
            .await;
            if let Some(notice) = notice {
                self.take(notice).await;
            }
        }
        self.events
    }
}

fn ended<'a>(events: &'a [AgentEvent], id: &str) -> &'a ItemContent {
    let last = events
        .iter()
        .rfind(|event| {
            matches!(event, AgentEvent::ItemStarted(item) | AgentEvent::ItemUpdated(item) | AgentEvent::ItemCompleted(item) if item.id == id)
        });
    match last {
        Some(AgentEvent::ItemCompleted(item)) => &item.content,
        other => panic!("{id} does not end with ItemCompleted: {other:?}"),
    }
}

fn run_agent(
    label: &str,
    status: ItemStatus,
    summary: Option<&str>,
    model: &str,
    place: RunPlace,
) -> ItemContent {
    ItemContent::Subagent {
        agent_type: "workflow-subagent".into(),
        description: label.into(),
        status,
        summary: summary.map(str::to_owned),
        model: Some(model.into()),
        effort: None,
        in_run: Some(place),
    }
}

fn queued(item: &ThreadItem) -> bool {
    matches!(&item.content, ItemContent::Subagent { in_run: Some(place), .. } if place.queued)
}

fn children_of<'a>(events: &'a [AgentEvent], parent: &str) -> Vec<&'a str> {
    let mut children = Vec::new();
    for event in events {
        if let AgentEvent::ItemStarted(item) = event
            && item.parent_item_id.as_deref() == Some(parent)
            && !children.contains(&item.id.as_str())
        {
            children.push(item.id.as_str());
        }
    }
    children
}

#[test]
fn a_workflow_run_is_its_tool_call_with_one_subagent_per_agent() {
    const RUN: &str = "toolu_010000000000000000000001";
    let events = smol::block_on(WorkflowReplay::new("workflow_run").finish());

    let ItemContent::ToolCall {
        name,
        input,
        output: Some(output),
        status: ItemStatus::Completed,
        workflow: Some(workflow),
        ..
    } = ended(&events, RUN)
    else {
        panic!("the run is not a completed tool call");
    };
    assert_eq!(name, "Workflow");
    assert!(
        input["script"]
            .as_str()
            .is_some_and(|script| script.contains("name: 'scout-wrap'"))
    );
    assert!(output.starts_with("Workflow launched in background. Task ID: w00000001"));
    let phase = |index, title: &str| WorkflowPhase {
        index,
        title: title.into(),
    };
    assert_eq!(
        **workflow,
        Workflow {
            name: "scout-wrap".into(),
            description: "Two parallel scouts, then one wrap agent".into(),
            phases: vec![phase(1, "Scout"), phase(2, "Wrap")],
            summary: Some(
                r#"Dynamic workflow "Two parallel scouts, then one wrap agent" completed"#.into(),
            ),
        }
    );
    assert!(subagent_snapshots(&events, RUN).is_empty());
    assert_any_ev!(events, AgentEvent::ItemBackgrounded { item_id, parent_item_id: None } if item_id == RUN);
    assert_any_ev!(events, AgentEvent::BackgroundTaskList { tasks } if tasks.iter().any(|task| task.kind == crate::BackgroundKind::Other && task.item_id.as_deref() == Some(RUN)));

    let agents = [
        (1, 1, "scout:a", "Acknowledged."),
        (2, 1, "scout:b", "Acknowledged"),
        (3, 2, "wrap", "done"),
    ];
    assert_eq!(
        children_of(&events, RUN),
        agents
            .map(|(index, ..)| format!("{RUN}:{index}"))
            .each_ref()
    );
    for (index, phase, label, result) in agents {
        let id = format!("{RUN}:{index}");
        assert_eq!(
            *ended(&events, &id),
            run_agent(
                label,
                ItemStatus::Completed,
                Some(result),
                "claude-sonnet-5-5",
                RunPlace {
                    phase: Some(phase),
                    ..RunPlace::default()
                }
            )
        );
        assert_any_ev!(events, AgentEvent::ItemCompleted(ThreadItem { parent_item_id: Some(parent), content: ItemContent::AssistantMessage { text, .. }, .. })
            if *parent == id && text == result);
    }
    let waited: Vec<_> = subagent_snapshots(&events, &format!("{RUN}:2"))
        .into_iter()
        .map(queued)
        .collect();
    assert_eq!(waited, [true, false, false]);
    assert!(!queued(subagent_snapshots(&events, &format!("{RUN}:1"))[0]));
}

#[test]
fn a_stopped_workflow_run_ends_each_agent_as_the_harness_reported_it() {
    const RUN: &str = "toolu_010000000000000000000003";
    let events = smol::block_on(async {
        let mut replay = WorkflowReplay::new("workflow_stopped");
        let long = format!("{RUN}:3");
        replay.feed_through(8).await;
        replay
            .read_until(|event| {
                matches!(event, AgentEvent::ItemCompleted(ThreadItem { parent_item_id: Some(parent), .. }) if *parent == long)
            })
            .await;
        replay.feed_through(10).await;
        let stopped = replay
            .read_until(|event| {
                matches!(event, AgentEvent::ItemStarted(ThreadItem { parent_item_id: Some(parent), content: ItemContent::CommandExecution { .. }, .. }) if *parent == long)
            })
            .await;
        assert!(
            !stopped,
            "the stopped agent's transcript is still read after its stop"
        );
        replay.finish().await
    });

    assert_ev!(ended(&events, RUN), ItemContent::ToolCall { status: ItemStatus::Interrupted, workflow: Some(workflow), .. }
        if workflow.summary.as_deref() == Some("One failing agent, then a long agent to stop"));
    assert_ev!(ended(&events, &format!("{RUN}:1")), ItemContent::Subagent { status: ItemStatus::Failed, model: Some(model), summary: Some(error), .. }
        if model == "claude-does-not-exist-9" && error.contains("claude-does-not-exist-9"));
    assert_ev!(ended(&events, &format!("{RUN}:2")), ItemContent::Subagent { status: ItemStatus::Completed, summary: Some(result), .. } if result == "ok");
    assert_ev!(ended(&events, &format!("{RUN}:3")), ItemContent::Subagent { status: ItemStatus::Interrupted, summary: Some(reason), .. }
        if reason == "Stopped because the workflow was stopped");
    assert_any_ev!(events, AgentEvent::ItemCompleted(ThreadItem { parent_item_id: Some(parent), content: ItemContent::CommandExecution { command, output, status: ItemStatus::Failed, .. }, .. })
        if *parent == format!("{RUN}:3") && command == "sleep 90" && output.starts_with("The user doesn't want to proceed with this tool use."));
}

fn workflow_frames(run: &str, task: &str, progress: Value, end: Value) -> Vec<Value> {
    let mut end = end;
    for (key, value) in [
        ("type", json!("system")),
        ("subtype", json!("task_notification")),
        ("task_id", json!(task)),
        ("tool_use_id", json!(run)),
        ("status", json!("completed")),
        (
            "summary",
            json!("Dynamic workflow \"Sweep the shelves\" completed"),
        ),
    ] {
        end[key] = value;
    }
    vec![
        json!({"type":"assistant","message":{"id":format!("msg-{run}"),"role":"assistant","content":[{"type":"tool_use","id":run,"name":"Workflow","input":{"scriptPath":"/work/example/sweep.js"}}]}}),
        json!({"type":"system","subtype":"task_started","task_id":task,"tool_use_id":run,"task_type":"local_workflow","workflow_name":"sweep","description":"Sweep the shelves"}),
        json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":run,"content":format!("Workflow launched in background. Task ID: {task}"),"is_error":false}]},"tool_use_result":{"status":"async_launched","taskId":task,"taskType":"local_workflow","workflowName":"sweep","summary":"Sweep the shelves","transcriptDir":"/work/example/run"}}),
        json!({"type":"system","subtype":"task_progress","task_id":task,"tool_use_id":run,"workflow_progress":progress}),
        end,
    ]
}

fn feed_workflow(mapper: &mut Mapper, frames: Vec<Value>) -> Vec<AgentEvent> {
    let mut events: Vec<_> = frames
        .into_iter()
        .flat_map(|frame| mapper.on_message(frame))
        .collect();
    for id in std::mem::take(&mut mapper.tailed) {
        events.extend(mapper.on_tail_notice(SubagentTailNotice {
            parent_id: id,
            events: Vec::new(),
            model: None,
            user_rows: 0,
            stopped: true,
        }));
    }
    events
}

#[test]
fn a_trimmed_end_frame_resets_nothing_and_interrupts_no_agent_it_leaves_out() {
    let events = feed_workflow(
        &mut Mapper::new(),
        workflow_frames(
            "run",
            "task",
            json!([
                {"type":"workflow_phase","index":1,"title":"Dust"},
                {"type":"workflow_agent","index":1,"label":"top","phaseIndex":1,"phaseTitle":"Dust","agentId":"agent-1","agentType":"Explore","model":"claude-sonnet-5-5","state":"done","startedAt":10,"queuedAt":9,"tokens":120,"toolCalls":2,"durationMs":5,"resultPreview":"Top is clean"},
                {"type":"workflow_agent","index":2,"label":"middle","phaseIndex":1,"phaseTitle":"Dust","agentId":"agent-2","model":"claude-sonnet-5-5","state":"start","startedAt":11,"queuedAt":9},
                {"type":"workflow_agent","index":3,"label":"bottom","phaseIndex":1,"phaseTitle":"Dust","agentId":"agent-3","model":"claude-sonnet-5-5","state":"start","startedAt":12,"queuedAt":9},
            ]),
            json!({
                "workflow_progress": [
                    {"type":"workflow_phase","index":1,"title":"Dust"},
                    {"type":"workflow_agent","index":1,"label":"top","phaseIndex":1,"agentId":"agent-1","state":"done","startedAt":10,"queuedAt":9,"tokens":120,"toolCalls":2,"durationMs":5},
                    {"type":"workflow_agent","index":2,"label":"middle","phaseIndex":1,"agentId":"agent-2","state":"start","startedAt":11,"queuedAt":9},
                ],
                "workflow_progress_omitted": 1,
            }),
        ),
    );

    let dust = RunPlace {
        phase: Some(1),
        ..RunPlace::default()
    };
    let mut top = run_agent(
        "top",
        ItemStatus::Completed,
        Some("Top is clean"),
        "claude-sonnet-5-5",
        dust.clone(),
    );
    if let ItemContent::Subagent { agent_type, .. } = &mut top {
        *agent_type = "Explore".into();
    }
    assert_eq!(*ended(&events, "run:1"), top);
    for (id, label, status) in [
        ("run:2", "middle", ItemStatus::Interrupted),
        ("run:3", "bottom", ItemStatus::Completed),
    ] {
        assert_eq!(
            *ended(&events, id),
            run_agent(label, status, None, "claude-sonnet-5-5", dust.clone())
        );
    }
}

#[test]
fn a_resumed_run_reuses_the_first_runs_agent_only_when_it_is_known() {
    let row = json!([{"type":"workflow_agent","index":1,"label":"top","agentId":"agent-1","model":"claude-sonnet-5-5","state":"done","startedAt":10,"resultPreview":"Top is clean"}]);
    let mut cached = row.clone();
    cached[0]["cached"] = json!(true);
    let first = workflow_frames(
        "first",
        "task-1",
        row.clone(),
        json!({"workflow_progress": row}),
    );
    let second = || {
        workflow_frames(
            "second",
            "task-2",
            cached.clone(),
            json!({"workflow_progress": cached}),
        )
    };
    let reuses = |cached_from: Option<&str>| {
        run_agent(
            "top",
            ItemStatus::Completed,
            Some("Top is clean"),
            "claude-sonnet-5-5",
            RunPlace {
                cached_from: cached_from.map(str::to_owned),
                ..RunPlace::default()
            },
        )
    };
    let reads_a_transcript = |mapper: &mut Mapper| {
        mapper
            .take_tail_requests()
            .iter()
            .any(|request| matches!(request, TailRequest::Start { parent_id, .. } if parent_id == "second:1"))
    };

    let mut mapper = Mapper::new();
    feed_workflow(&mut mapper, first);
    assert_eq!(
        *ended(&feed_workflow(&mut mapper, second()), "second:1"),
        reuses(Some("first:1"))
    );
    assert!(!reads_a_transcript(&mut mapper));

    let mut fresh = Mapper::new();
    assert_eq!(
        *ended(&feed_workflow(&mut fresh, second()), "second:1"),
        reuses(None)
    );
    assert!(reads_a_transcript(&mut fresh));
}

#[test]
fn a_retried_workflow_agent_is_read_from_its_new_transcript_after_its_tail_stopped() {
    const RUN: &str = "toolu_010000000000000000000003";
    const RETRY: &str = "a0000000000000007";
    let bad_model = format!("{RUN}:1");
    let events = smol::block_on(async {
        let mut replay = WorkflowReplay::new("workflow_stopped");
        replay.feed_through(8).await;
        let drained = loop {
            let notice = replay.next_notice().await;
            if notice.parent_id == bad_model && notice.stopped {
                break notice;
            }
            replay.take(notice).await;
        };
        let transcript_dir = replay
            .trace
            .iter()
            .find_map(|line| {
                j(line)
                    .str_ptr("/tool_use_result/transcriptDir")
                    .map(PathBuf::from)
            })
            .unwrap();
        std::fs::write(
            transcript_dir.join(format!("agent-{RETRY}.jsonl")),
            [
                json!({"type":"user","uuid":"00000000-0000-4000-8000-000000000091","parentUuid":null,"isSidechain":true,"agentId":RETRY,"message":{"role":"user","content":"Reply with exactly ok. Use no tools."},"timestamp":"2026-12-21T01:36:19.400Z"}),
                json!({"type":"assistant","uuid":"00000000-0000-4000-8000-000000000092","parentUuid":"00000000-0000-4000-8000-000000000091","isSidechain":true,"agentId":RETRY,"message":{"id":"msg_0000000000000000000000091","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"text","text":"ok on retry"}],"stop_reason":"end_turn"},"timestamp":"2026-12-21T01:36:20.100Z"}),
            ]
            .map(|row| format!("{row}\n"))
            .concat(),
        )
        .unwrap();
        let mut retry = j(&replay.trace[7]);
        for entry in retry["workflow_progress"].as_array_mut().unwrap() {
            if entry["index"] == 1 {
                entry["agentId"] = json!(RETRY);
                entry["state"] = json!("start");
                entry["attempt"] = json!(2);
                entry.as_object_mut().unwrap().remove("error");
            }
        }
        replay.feed(retry).await;
        replay.take(drained).await;
        for line in &mut replay.trace[8..] {
            *line = line.replace("a0000000000000006", RETRY);
        }
        replay.finish().await
    });

    let mut prompts = Vec::new();
    for event in &events {
        if let AgentEvent::ItemCompleted(ThreadItem {
            id,
            parent_item_id: Some(parent),
            content: ItemContent::UserMessage { .. },
            ..
        }) = event
            && *parent == bad_model
            && !prompts.contains(id)
        {
            prompts.push(id.clone());
        }
    }
    assert_eq!(prompts.len(), 2, "both attempts' prompts are shown");
    assert_any_ev!(events, AgentEvent::ItemUpdated(ThreadItem { id, content: ItemContent::Subagent { status: ItemStatus::InProgress, summary: Some(cleared), .. }, .. })
        if *id == bad_model && cleared.is_empty());
    assert_any_ev!(events, AgentEvent::ItemCompleted(ThreadItem { parent_item_id: Some(parent), content: ItemContent::AssistantMessage { text, .. }, .. })
        if *parent == bad_model && text == "ok on retry");
}

#[test]
fn a_predicted_prompt_is_passed_on_as_claude_wrote_it() {
    let events = feed(
        &mut Mapper::new(),
        r#"{"type":"prompt_suggestion","suggestion":"yes, write the tests","uuid":"00000000-0000-4000-8000-000000000001","session_id":"native"}"#,
    );
    assert_ev!(events.as_slice(), [AgentEvent::PromptSuggested { suggestion }] if suggestion == "yes, write the tests");
}

fn started(mapper: &mut Mapper) {
    feed(
        mapper,
        r#"{"type":"system","subtype":"init","session_id":"native","permissionMode":"default"}"#,
    );
}

#[test]
fn a_cleared_conversation_is_resumed_under_its_new_session() {
    let mut mapper = Mapper::new();
    started(&mut mapper);
    let events = feed(
        &mut mapper,
        r#"{"type":"conversation_reset","new_conversation_id":"00000000-0000-4000-8000-000000000001","trigger":"clear","uuid":"00000000-0000-4000-8000-000000000001","session_id":"native"}"#,
    );
    assert_ev!(events.as_slice(), [AgentEvent::CheckpointsCleared, AgentEvent::ContextCompacted(cleared)] if cleared.trigger.as_deref() == Some("clear"));
    let events = feed(
        &mut mapper,
        r#"{"type":"system","subtype":"init","session_id":"after-clear","permissionMode":"default"}"#,
    );
    assert_any_ev!(events, AgentEvent::SessionStarted { resume, .. } if resume.0 == json!({ "session_id": "after-clear" }));
}

#[test]
fn a_scheduled_wake_is_listed_and_names_its_prompt_when_it_fires() {
    let mut mapper = Mapper::new();
    started(&mut mapper);
    let events = feed(
        &mut mapper,
        r#"{"type":"control_request","request_id":"hook-1","request":{"subtype":"hook_callback","callback_id":"tcode-stop","input":{"session_id":"native","hook_event_name":"Stop","stop_hook_active":false,"background_tasks":[],"session_crons":[{"id":"1a2b3c4d","schedule":"*/2 * * * *","recurring":true,"prompt":"Check the build","next_fire_at":1700000120000.5},{"id":"5e6f7a8b","schedule":"4 10 * * *","recurring":false,"prompt":"Go on","loop":true,"next_fire_at":1700000240000}]}}}"#,
    );
    assert_eq!(
        events,
        [AgentEvent::ScheduledWakes {
            wakes: vec![
                crate::ScheduledWake {
                    id: "1a2b3c4d".into(),
                    schedule: "*/2 * * * *".into(),
                    prompt: "Check the build".into(),
                    recurring: true,
                    next_at: Some(1_700_000_120_000),
                    ends_with_process: false,
                },
                crate::ScheduledWake {
                    id: "5e6f7a8b".into(),
                    schedule: "4 10 * * *".into(),
                    prompt: "Go on".into(),
                    recurring: false,
                    next_at: Some(1_700_000_240_000),
                    ends_with_process: true,
                },
            ]
        }]
    );
    let prompt = r#"{"type":"control_request","request_id":"hook-2","request":{"subtype":"hook_callback","callback_id":"tcode-prompt","input":{"session_id":"native","hook_event_name":"UserPromptSubmit","prompt":"Check the build"}}}"#;
    assert!(feed(&mut mapper, prompt).is_empty());
    feed(
        &mut mapper,
        r#"{"type":"command_lifecycle","command_uuid":"00000000-0000-4000-8000-000000000002","state":"started","wakeup_source":"loop_wakeup","session_id":"native"}"#,
    );
    assert_ev!(feed(&mut mapper, prompt).as_slice(), [AgentEvent::WokenOnSchedule { prompt }, AgentEvent::TurnStarted { .. }] if prompt == "Check the build");
    assert_eq!(mapper.take_outgoing().len(), 3);
}

#[test]
fn a_call_the_harness_denied_is_declined() {
    let mut mapper = Mapper::new();
    started(&mut mapper);
    let mut events = Vec::new();
    for line in [
        r#"{"type":"assistant","message":{"id":"msg-1","role":"assistant","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"whoami"}}]},"parent_tool_use_id":null,"session_id":"native"}"#,
        r#"{"type":"system","subtype":"permission_denied","tool_name":"Bash","tool_use_id":"toolu_1","decision_reason_type":"rule","message":"Permission denied.","session_id":"native"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","is_error":true,"content":"Permission denied."}]},"parent_tool_use_id":null,"session_id":"native"}"#,
    ] {
        events = feed(&mut mapper, line);
    }
    assert_any_ev!(events, AgentEvent::ItemCompleted(item) if matches!(&item.content, ItemContent::CommandExecution { status: ItemStatus::Declined, output, .. } if output == "Permission denied."));
}

#[test]
fn a_background_command_that_ended_shows_what_it_printed() {
    let mut mapper = Mapper::new();
    started(&mut mapper);
    for line in [
        r#"{"type":"assistant","message":{"id":"msg-1","role":"assistant","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"make","run_in_background":true}}]},"parent_tool_use_id":null,"session_id":"native"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"Running in background with ID: b1"}]},"tool_use_result":{"backgroundTaskId":"b1"},"parent_tool_use_id":null,"session_id":"native"}"#,
        r#"{"type":"system","subtype":"task_notification","task_id":"b1","tool_use_id":"toolu_1","status":"completed","output_file":"","summary":"done","session_id":"native"}"#,
    ] {
        feed(&mut mapper, line);
    }
    let request = mapper.take_outgoing().pop().unwrap();
    assert_eq!(
        request["request"],
        json!({ "subtype": "get_task_output", "task_id": "b1" })
    );
    let events = feed(
        &mut mapper,
        &json!({ "type": "control_response", "response": {
            "subtype": "success",
            "request_id": request["request_id"],
            "response": { "output": "built\n", "total_bytes": 6, "truncated": false },
        }})
        .to_string(),
    );
    assert_any_ev!(events, AgentEvent::ItemCompleted(item) if matches!(&item.content, ItemContent::CommandExecution { status: ItemStatus::Completed, output, .. } if output == "Running in background with ID: b1\n\nbuilt\n"));
}

#[test]
fn a_hook_is_shown_when_it_failed_or_spoke_to_the_model() {
    let mut mapper = Mapper::new();
    started(&mut mapper);
    let mut hook = |event: &str, outcome: &str, output: &str| {
        feed(
            &mut mapper,
            &json!({ "type": "system", "subtype": "hook_response", "hook_id": "hook-1",
                "hook_name": event, "hook_event": event, "output": output, "stdout": output,
                "stderr": "", "exit_code": 0, "outcome": outcome, "session_id": "native" })
            .to_string(),
        )
        .len()
    };
    assert_eq!(hook("SessionStart", "success", "Use the staging host"), 1);
    assert_eq!(hook("PreToolUse", "error", "blocked"), 1);
    assert_eq!(
        hook("PostToolUse", "success", r#"{"systemMessage":"Formatted"}"#),
        1
    );
    assert_eq!(hook("PostToolUse", "success", "formatted 3 files"), 0);
    assert_eq!(hook("SessionStart", "success", ""), 0);
}

